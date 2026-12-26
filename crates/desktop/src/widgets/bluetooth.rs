//! The Bluetooth widget's data: the paired devices, which are connected, their battery, and connecting
//! and disconnecting headphones and speakers. How it looks: `bluetooth/view.rs`.
//!
//! A thread of its own while a Bluetooth widget is there. Windows tells it what changes (two device
//! watchers, one for each kind of Bluetooth, and the radio); only the battery is asked for, now and
//! then, as Windows tells of no change to it.
//!
//! A sound device is connected while Windows can play through it, not while there is a Bluetooth link
//! to it: AirPods keep their link after they are disconnected.
//!
//! Windows has no way for an app to connect any device. Sound devices can be asked to
//! (`KSPROPERTY_ONESHOT_RECONNECT`, what Windows' own Connect button does); a mouse, a keyboard or a
//! controller connects by itself once it is on, and nothing here offers it.

mod view;

use super::data::{post_widget, Got};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use windows::core::{h, Interface, GUID, HSTRING, PCWSTR};
use windows::Devices::Bluetooth::GenericAttributeProfile::{GattCharacteristicUuids, GattCommunicationStatus, GattServiceUuids};
use windows::Devices::Bluetooth::{BluetoothCacheMode, BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind, DeviceInformationUpdate, DeviceWatcher};
use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Foundation::{IPropertyValue, TypedEventHandler};
use windows::Storage::Streams::DataReader;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::{DEVPROPTYPE, DEVPROP_TYPE_BYTE};
use windows::Win32::Foundation::{DEVPROPKEY, PROPERTYKEY};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::*;
use windows::Win32::System::Com::StructuredStorage::PropVariantToGUID;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ};
use windows_collections::IMapView;

/// A device asked to connect (or not to) has this long.
const PATIENCE: Duration = Duration::from_secs(15);
/// "Couldn't connect" is said for this long.
const SAY_FAILED: Duration = Duration::from_secs(5);
/// The battery is asked for again, while something is connected.
const BATTERY_EACH: Duration = Duration::from_secs(300);
/// And this soon after a device connected: Windows does not know it at once.
const BATTERY_SOON: [Duration; 2] = [Duration::from_secs(4), Duration::from_secs(20)];

/// The battery level Windows keeps for a Bluetooth device, in percent. (Not in its documentation; what
/// its own Bluetooth page shows.)
const BATTERY: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5), pid: 2 };
const CONTAINER: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c), pid: 2 };

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) enum Power {
    /// This PC has no Bluetooth (or a switch turned it off for good).
    #[default]
    Missing,
    Off,
    On,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct Device {
    pub id: String,
    pub name: String,
    /// "headphones", "speaker", "mouse", "keyboard", "gamepad", "phone", "pen", "watch", "computer" or "".
    pub kind: &'static str,
    pub connected: bool,
    pub battery: Option<u8>,
    /// It can be connected and disconnected from here.
    pub can: bool,
    /// Asked to connect (true) or disconnect.
    pub busy: Option<bool>,
    pub failed: bool,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct Snapshot {
    pub power: Power,
    /// The devices are known (the first look is done).
    pub known: bool,
    pub devices: Vec<Device>,
}

impl Snapshot {
    /// As the widget host takes it.
    pub fn json(&self) -> Value {
        let devices: Vec<Value> = self
            .devices
            .iter()
            .map(|d| json!({ "id": d.id, "name": d.name, "kind": d.kind, "connected": d.connected, "battery": d.battery, "can": d.can, "busy": d.busy.map(|on| if on { "on" } else { "off" }), "failed": d.failed }))
            .collect();
        json!({ "power": match self.power { Power::Missing => "", Power::Off => "off", Power::On => "on" }, "known": self.known, "devices": devices })
    }
}

/// What the widget asks for.
pub(crate) enum Do {
    Connect(String, bool),
    Radio(bool),
}

enum Told {
    Is(Found),
    Changed(DeviceInformationUpdate),
    Gone(String),
    /// A watcher has told of all there are.
    All,
    Radio,
    /// A sound device came, went, connected or disconnected.
    Sound,
    Do(Do),
    /// The widget is gone.
    Stop,
}

/// A paired device as a watcher tells of it. One with both kinds of Bluetooth is told of twice.
#[derive(Clone, Default)]
struct Found {
    id: String,
    name: String,
    le: bool,
    /// Twelve hex digits.
    address: String,
    container: Option<GUID>,
    kind: &'static str,
    connected: bool,
}

#[derive(Default)]
pub(super) struct State {
    ask: Option<Sender<Told>>,
    gen: u64,
    pub now: Snapshot,
    marks: Vec<view::Mark>,
}

impl State {
    pub fn watch(&mut self, present: bool) {
        if present && self.ask.is_none() {
            self.gen += 1;
            let gen = self.gen;
            #[cfg(debug_assertions)]
            if let Some(f) = std::env::var_os("DBX_BLUETOOTH") {
                return self.ask = Some(made_up(gen, f.into()));
            }
            let (send, receive) = channel();
            self.ask = Some(send.clone());
            let r = std::thread::Builder::new().name("dbx-bluetooth".into()).spawn(move || run(gen, send, receive));
            if let Err(e) = r {
                log::warn!("bluetooth: no thread: {e}");
            }
        } else if let Some(a) = self.ask.take_if(|_| !present) {
            let _ = a.send(Told::Stop);
            self.gen += 1;
            (self.now, self.marks) = Default::default();
        }
    }

    fn fresh(&self, gen: u64, s: &Snapshot) -> bool {
        gen == self.gen && self.now != *s
    }

    pub fn ask(&self, what: Do) {
        if let Some(a) = &self.ask {
            let _ = a.send(Told::Do(what));
        }
    }
}

/// Tests: the devices in a file (`Snapshot::json`), read again as it changes. What is asked for is
/// done after a second.
#[cfg(debug_assertions)]
fn made_up(gen: u64, file: std::path::PathBuf) -> Sender<Told> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let mut had = String::new();
        let mut asked: Option<(String, bool, Instant)> = None;
        let mut s = Snapshot::default();
        loop {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            if text != had {
                if let Ok(v) = serde_json::from_str::<Value>(&text) {
                    let kinds = ["headphones", "speaker", "mouse", "keyboard", "gamepad", "phone", "pen", "watch", "computer"];
                    let one = |d: &Value| Device {
                        id: d["id"].as_str().unwrap_or("").into(),
                        name: d["name"].as_str().unwrap_or("").into(),
                        kind: kinds.iter().find(|k| d["kind"] == **k).copied().unwrap_or(""),
                        connected: d["connected"] == true,
                        battery: d["battery"].as_u64().map(|b| b as u8),
                        can: d["can"] == true,
                        busy: None,
                        failed: d["failed"] == true,
                    };
                    let power = if v["power"] == "on" { Power::On } else if v["power"] == "off" { Power::Off } else { Power::Missing };
                    s = Snapshot { power, known: true, devices: v["devices"].as_array().map(|a| a.iter().map(one).collect()).unwrap_or_default() };
                    post_widget(Got::Bluetooth(gen, s.clone()));
                }
                had = text;
            }
            match receive.recv_timeout(Duration::from_millis(100)) {
                Ok(Told::Do(Do::Connect(id, on))) => {
                    s.devices.iter_mut().filter(|d| d.id == id).for_each(|d| d.busy = Some(on));
                    asked = Some((id, on, Instant::now()));
                    post_widget(Got::Bluetooth(gen, s.clone()));
                }
                Ok(Told::Do(Do::Radio(on))) => {
                    s.power = if on { Power::On } else { Power::Off };
                    post_widget(Got::Bluetooth(gen, s.clone()));
                }
                Ok(Told::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                _ => {}
            }
            if let Some((id, on, _)) = asked.take_if(|a| a.2.elapsed().as_secs() >= 1) {
                s.devices.iter_mut().filter(|d| d.id == id).for_each(|d| (d.busy, d.connected) = (None, on));
                s.devices.sort_by_key(|d| (!d.connected, d.name.to_lowercase()));
                post_widget(Got::Bluetooth(gen, s.clone()));
            }
        }
    });
    send
}

// ------------------------------------------------------------ what a watcher tells

fn number(p: &IMapView<HSTRING, windows::core::IInspectable>, key: &HSTRING) -> Option<u32> {
    let v: IPropertyValue = p.Lookup(key).ok()?.cast().ok()?;
    v.GetUInt32().ok().or_else(|| v.GetUInt16().ok().map(u32::from)).or_else(|| v.GetUInt8().ok().map(u32::from))
}

fn value(p: &IMapView<HSTRING, windows::core::IInspectable>, key: &HSTRING) -> Option<IPropertyValue> {
    p.Lookup(key).ok()?.cast().ok()
}

const CONNECTED: &HSTRING = h!("System.Devices.Aep.IsConnected");
const WANTED: [&HSTRING; 6] = [
    CONNECTED,
    h!("System.Devices.Aep.ContainerId"),
    h!("System.Devices.Aep.DeviceAddress"),
    h!("System.Devices.Aep.Bluetooth.Cod.Major"),
    h!("System.Devices.Aep.Bluetooth.Cod.Minor"),
    h!("System.Devices.Aep.Bluetooth.Le.Appearance"),
];

fn found(d: &DeviceInformation, le: bool) -> Option<Found> {
    let p = d.Properties().ok()?;
    let address: String = value(&p, WANTED[2]).and_then(|v| v.GetString().ok()).map(|s| s.to_string()).unwrap_or_default();
    let kind = if le { kind_le(number(&p, WANTED[5]).unwrap_or(0)) } else { kind_classic(number(&p, WANTED[3]).unwrap_or(0), number(&p, WANTED[4]).unwrap_or(0)) };
    Some(Found {
        id: d.Id().ok()?.to_string(),
        name: d.Name().map(|n| own_name(&n.to_string())).unwrap_or_default(),
        le,
        address: address.chars().filter(char::is_ascii_hexdigit).collect::<String>().to_ascii_lowercase(),
        container: value(&p, WANTED[1]).and_then(|v| v.GetGuid().ok()),
        kind,
        connected: value(&p, CONNECTED).and_then(|v| v.GetBoolean().ok()).unwrap_or(false),
    })
}

/// AirPods and others of Apple's add " - Find My" to the name they were given.
fn own_name(s: &str) -> String {
    s.strip_suffix(" - Find My").unwrap_or(s).to_string()
}

/// What a device says it is (the Bluetooth class of device: its major and minor part).
fn kind_classic(major: u32, minor: u32) -> &'static str {
    match (major, minor) {
        (1, _) => "computer",
        (2, _) => "phone",
        (4, 5 | 7 | 8 | 10) => "speaker",
        (4, _) => "headphones",
        (5, m) => match (m >> 4 & 3, m & 15) {
            (_, 1 | 2) => "gamepad",
            (_, 5) => "pen",
            (1 | 3, _) => "keyboard",
            (2, _) => "mouse",
            _ => "",
        },
        (7, 1) => "watch",
        _ => "",
    }
}

/// The same for Bluetooth Low Energy (its appearance).
fn kind_le(a: u32) -> &'static str {
    match (a >> 6, a & 63) {
        (1, _) => "phone",
        (2, _) => "computer",
        (3, _) => "watch",
        (15, 1) => "keyboard",
        (15, 2) => "mouse",
        (15, 3 | 4) => "gamepad",
        (15, 5 | 7) => "pen",
        (33, _) => "speaker",
        (37, _) => "headphones",
        _ => "",
    }
}

fn watcher(le: bool, to: &Sender<Told>) -> windows::core::Result<DeviceWatcher> {
    let which = if le { BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)? } else { BluetoothDevice::GetDeviceSelectorFromPairingState(true)? };
    let wanted: Vec<HSTRING> = WANTED.iter().map(|w| (*w).clone()).collect();
    let props = windows_collections::IVectorView::<HSTRING>::from(wanted);
    let w = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(&which, &props, DeviceInformationKind::AssociationEndpoint)?;
    let t = to.clone();
    w.Added(&TypedEventHandler::new(move |_, d: windows::core::Ref<DeviceInformation>| {
        if let Some(f) = d.as_ref().and_then(|d| found(d, le)) {
            let _ = t.send(Told::Is(f));
        }
        Ok(())
    }))?;
    let t = to.clone();
    w.Updated(&TypedEventHandler::new(move |_, d: windows::core::Ref<DeviceInformationUpdate>| {
        if let Some(d) = d.as_ref() {
            let _ = t.send(Told::Changed(d.clone()));
        }
        Ok(())
    }))?;
    let t = to.clone();
    w.Removed(&TypedEventHandler::new(move |_, d: windows::core::Ref<DeviceInformationUpdate>| {
        if let Some(id) = d.as_ref().and_then(|d| d.Id().ok()) {
            let _ = t.send(Told::Gone(id.to_string()));
        }
        Ok(())
    }))?;
    let t = to.clone();
    w.EnumerationCompleted(&TypedEventHandler::new(move |_, _| {
        let _ = t.send(Told::All);
        Ok(())
    }))?;
    w.Start()?;
    Ok(w)
}

fn radio() -> Option<Radio> {
    let all = Radio::GetRadiosAsync().ok()?.join().ok()?;
    all.into_iter().find(|r| r.Kind().is_ok_and(|k| k == RadioKind::Bluetooth))
}

fn power(r: Option<&Radio>) -> Power {
    match r.and_then(|r| r.State().ok()) {
        Some(RadioState::On) => Power::On,
        Some(RadioState::Off) => Power::Off,
        _ => Power::Missing,
    }
}

// ------------------------------------------------------------ connecting

/// The way to a Bluetooth sound output's driver, where it takes "connect" and "disconnect".
struct Audio {
    container: Option<GUID>,
    /// The driver's path: a device's address is in it.
    path: String,
    /// Windows can play through it now.
    active: bool,
    control: IKsControl,
}

impl Audio {
    /// Those there are, connected or not.
    fn all() -> windows::core::Result<Vec<Audio>> {
        let mut out = vec![];
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let all = en.EnumAudioEndpoints(eRender, DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0 | DEVICE_STATE_NOTPRESENT.0))?;
            for i in 0..all.GetCount()? {
                let one = || -> windows::core::Result<Option<Audio>> {
                    let d = all.Item(i)?;
                    let to = d.Activate::<IDeviceTopology>(CLSCTX_ALL, None)?.GetConnector(0)?.GetDeviceIdConnectedTo()?;
                    let path = to.to_string().unwrap_or_default().to_ascii_lowercase();
                    let filter = en.GetDevice(PCWSTR(to.0));
                    CoTaskMemFree(Some(to.0 as _));
                    if !path.contains("bth") {
                        return Ok(None);
                    }
                    let control = filter?.Activate::<IKsControl>(CLSCTX_ALL, None)?;
                    let store = d.OpenPropertyStore(STGM_READ)?;
                    let container = store.GetValue(&PROPERTYKEY { fmtid: CONTAINER.fmtid, pid: CONTAINER.pid }).and_then(|v| PropVariantToGUID(&v)).ok();
                    let a = Audio { container, path, active: d.GetState()? == DEVICE_STATE_ACTIVE, control };
                    Ok(a.supports().then_some(a))
                };
                // (An output whose driver is gone fails here, and is none that could be connected.)
                if let Ok(Some(a)) = one() {
                    out.push(a);
                }
            }
        }
        Ok(out)
    }

    fn of(&self, f: &Found) -> bool {
        (!f.address.is_empty() && self.path.contains(&f.address)) || (f.container.is_some() && f.container == self.container)
    }

    fn property(&self, id: KSPROPERTY_BTAUDIO, flags: u32, out: *mut u32) -> windows::core::Result<()> {
        let p = KSIDENTIFIER { Anonymous: KSIDENTIFIER_0 { Anonymous: KSIDENTIFIER_0_0 { Set: KSPROPSETID_BtAudio, Id: id.0 as u32, Flags: flags } } };
        let (mut got, n) = (0u32, if out.is_null() { 0 } else { 4 });
        unsafe { self.control.KsProperty(&p, std::mem::size_of::<KSIDENTIFIER>() as u32, out as _, n, &mut got) }
    }

    fn supports(&self) -> bool {
        let mut can = 0u32;
        self.property(KSPROPERTY_ONESHOT_RECONNECT, KSPROPERTY_TYPE_BASICSUPPORT, &mut can).is_ok()
    }

    /// Whether Windows plays through `f`. None: it is no sound device.
    fn plays(all: &[Audio], f: &Found) -> Option<bool> {
        all.iter().filter(|a| a.of(f)).map(|a| a.active).reduce(|a, b| a || b)
    }

    /// Asks. Whether it did, `active` tells a second or two later.
    fn connect(&self, on: bool) -> windows::core::Result<()> {
        self.property(if on { KSPROPERTY_ONESHOT_RECONNECT } else { KSPROPERTY_ONESHOT_DISCONNECT }, KSPROPERTY_TYPE_GET, std::ptr::null_mut())
    }
}

// ------------------------------------------------------------ the battery

fn property(id: &str, key: &DEVPROPKEY, buf: &mut [u8]) -> Option<(DEVPROPTYPE, usize)> {
    unsafe {
        let mut node = 0u32;
        let wide = HSTRING::from(id);
        if CM_Locate_DevNodeW(&mut node, PCWSTR(wide.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
            return None;
        }
        let (mut t, mut n) = (DEVPROPTYPE(0), buf.len() as u32);
        (CM_Get_DevNode_PropertyW(node, key, &mut t, Some(buf.as_mut_ptr()), &mut n, 0) == CR_SUCCESS).then_some((t, n as usize))
    }
}

/// Every part of a Bluetooth device Windows has now, by its instance id.
fn parts() -> Vec<String> {
    let mut v = vec![];
    for by in ["BTHENUM", "BTHHFENUM", "BTHLE", "BTHLEDEVICE"] {
        unsafe {
            let (by, flags) = (HSTRING::from(by), CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT);
            let mut n = 0u32;
            if CM_Get_Device_ID_List_SizeW(&mut n, PCWSTR(by.as_ptr()), flags) != CR_SUCCESS || n < 2 {
                continue;
            }
            let mut b = vec![0u16; n as usize];
            if CM_Get_Device_ID_ListW(PCWSTR(by.as_ptr()), &mut b, flags) == CR_SUCCESS {
                v.extend(b.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy));
            }
        }
    }
    v
}

/// What Windows says is left in `f`, in percent.
fn battery(f: &Found, parts: &[String]) -> Option<u8> {
    let of = |id: &str| {
        let mut g = [0u8; 16];
        (!f.address.is_empty() && id.to_ascii_lowercase().contains(&f.address))
            || f.container.is_some_and(|c| property(id, &CONTAINER, &mut g).is_some_and(|(_, n)| n == 16 && unsafe { std::ptr::read_unaligned(g.as_ptr() as *const GUID) } == c))
    };
    let kept = parts.iter().filter(|id| of(id)).find_map(|id| {
        let mut b = [0u8; 4];
        property(id, &BATTERY, &mut b).filter(|(t, n)| *t == DEVPROP_TYPE_BYTE && *n == 1 && b[0] <= 100).map(|_| b[0])
    });
    kept.or_else(|| f.le.then(|| battery_asked(&f.id).ok().flatten()).flatten())
}

/// Asked of the device itself: Bluetooth Low Energy has a service for it.
fn battery_asked(id: &str) -> windows::core::Result<Option<u8>> {
    let d = BluetoothLEDevice::FromIdAsync(&HSTRING::from(id))?.join()?;
    let services = d.GetGattServicesForUuidWithCacheModeAsync(GattServiceUuids::Battery()?, BluetoothCacheMode::Cached)?.join()?;
    for s in services.Services()? {
        for c in s.GetCharacteristicsForUuidAsync(GattCharacteristicUuids::BatteryLevel()?)?.join()?.Characteristics()? {
            let r = c.ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached)?.join()?;
            if r.Status()? == GattCommunicationStatus::Success {
                let level = DataReader::FromBuffer(&r.Value()?)?.ReadByte()?;
                return Ok((level <= 100).then_some(level));
            }
        }
    }
    Ok(None)
}

// ------------------------------------------------------------ the thread

/// Connected ones first, then by name; one with both kinds of Bluetooth once. `plays`: `Audio::plays`.
fn list(found: &BTreeMap<String, Found>, plays: impl Fn(&Found) -> Option<bool>) -> Vec<Found> {
    let mut v: Vec<Found> = vec![];
    for f in found.values().filter(|f| !f.name.trim().is_empty()) {
        let same = |o: &Found| (o.container.is_some() && o.container == f.container) || (!f.address.is_empty() && o.address == f.address);
        match v.iter_mut().find(|o| same(o)) {
            Some(o) => {
                let connected = o.connected || f.connected;
                // (The classic one is the one that can be connected.)
                if o.le && !f.le {
                    *o = Found { kind: if f.kind.is_empty() { o.kind } else { f.kind }, ..f.clone() };
                } else if o.kind.is_empty() {
                    o.kind = f.kind;
                }
                o.connected = connected;
            }
            None => v.push(f.clone()),
        }
    }
    for f in &mut v {
        f.connected = plays(f).unwrap_or(f.connected);
    }
    v.sort_by_key(|f| (!f.connected, f.name.to_lowercase(), f.id.clone()));
    v
}

fn run(gen: u64, me: Sender<Told>, told: Receiver<Told>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let radio = radio();
    if let Some(r) = &radio {
        let t = me.clone();
        let _ = r.StateChanged(&TypedEventHandler::new(move |_, _| {
            let _ = t.send(Told::Radio);
            Ok(())
        }));
    }
    let watchers: Vec<DeviceWatcher> = [false, true]
        .into_iter()
        .filter_map(|le| watcher(le, &me).map_err(|e| log::warn!("bluetooth: no watcher ({}): {e}", if le { "low energy" } else { "classic" })).ok())
        .collect();
    let mut all_told = watchers.len();
    let sound = unsafe { CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok().and_then(|en| {
        super::controls::sound::Told::new(&en, move || {
            let _ = me.send(Told::Sound);
        })
    });
    let mut found: BTreeMap<String, Found> = BTreeMap::new();
    let mut batteries: BTreeMap<String, Option<u8>> = BTreeMap::new();
    let mut asked: BTreeMap<String, (bool, Instant)> = BTreeMap::new();
    let mut failed: BTreeMap<String, Instant> = BTreeMap::new();
    let mut ask_battery: Vec<Instant> = vec![];
    let mut shown: Option<Snapshot> = None;
    'told: loop {
        // What came of what was asked for, and what is due next.
        let now = Instant::now();
        let audio = if found.is_empty() { vec![] } else { Audio::all().unwrap_or_default() };
        let devices = list(&found, |f| Audio::plays(&audio, f));
        asked.retain(|id, (on, since)| {
            let done = devices.iter().find(|d| d.id == *id).is_none_or(|d| d.connected == *on);
            if !done && since.elapsed() >= PATIENCE {
                failed.insert(id.clone(), now);
                return false;
            }
            !done
        });
        failed.retain(|_, t| t.elapsed() < SAY_FAILED);
        // One that connected: its battery, now and a little later.
        let new = devices.iter().any(|d| d.connected && !batteries.contains_key(&d.id));
        batteries.retain(|id, _| devices.iter().any(|d| d.connected && d.id == *id));
        if new {
            ask_battery = BATTERY_SOON.iter().map(|d| now + *d).collect();
        }
        if new || ask_battery.iter().any(|t| *t <= now) {
            ask_battery.retain(|t| *t > now);
            if ask_battery.is_empty() {
                ask_battery.push(now + BATTERY_EACH);
            }
            let parts = parts();
            for d in devices.iter().filter(|d| d.connected) {
                batteries.insert(d.id.clone(), battery(d, &parts));
            }
        }
        if batteries.is_empty() {
            ask_battery.clear();
        }
        let s = Snapshot {
            power: power(radio.as_ref()),
            known: all_told == 0,
            devices: devices
                .iter()
                .map(|d| Device {
                    id: d.id.clone(),
                    name: d.name.clone(),
                    kind: d.kind,
                    connected: d.connected,
                    battery: batteries.get(&d.id).copied().flatten(),
                    can: audio.iter().any(|a| a.of(d)),
                    busy: asked.get(&d.id).map(|a| a.0),
                    failed: failed.contains_key(&d.id),
                })
                .collect(),
        };
        if shown.as_ref() != Some(&s) {
            post_widget(Got::Bluetooth(gen, s.clone()));
            shown = Some(s);
        }
        let due = ask_battery.iter().copied().chain(asked.values().map(|(_, t)| *t + PATIENCE)).chain(failed.values().map(|t| *t + SAY_FAILED)).min();
        let first = match due {
            Some(t) => told.recv_timeout(t.saturating_duration_since(Instant::now()) + Duration::from_millis(5)),
            None => told.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let mut next = match first {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        // (They come several at once: all that are there, then one look.)
        while let Some(m) = next {
            // (A sound device that connects is there, gone and there again within a tenth of a second.)
            let more = Duration::from_millis(if matches!(m, Told::Sound) { 150 } else { 40 });
            match m {
                Told::Is(f) => {
                    found.insert(f.id.clone(), f);
                }
                Told::Changed(u) => {
                    if let (Ok(id), Ok(p)) = (u.Id(), u.Properties()) {
                        if let Some(f) = found.get_mut(&id.to_string()) {
                            if let Some(on) = value(&p, CONNECTED).and_then(|v| v.GetBoolean().ok()) {
                                f.connected = on;
                            }
                        }
                    }
                }
                Told::Gone(id) => {
                    found.remove(&id);
                }
                Told::All => all_told = all_told.saturating_sub(1),
                Told::Radio | Told::Sound => {}
                Told::Stop => break 'told,
                Told::Do(Do::Radio(on)) => {
                    if let Some(r) = &radio {
                        let r = r.SetStateAsync(if on { RadioState::On } else { RadioState::Off }).and_then(|a| a.join());
                        log::info!("bluetooth: turned {}: {r:?}", if on { "on" } else { "off" });
                    }
                }
                Told::Do(Do::Connect(id, on)) => {
                    if let Some(d) = devices.iter().find(|d| d.id == id) {
                        failed.remove(&id);
                        let took: Vec<_> = audio.iter().filter(|a| a.of(d)).map(|a| a.connect(on)).collect();
                        log::info!("bluetooth: a {} asked to {}: {took:?}", if d.kind.is_empty() { "device" } else { d.kind }, if on { "connect" } else { "disconnect" });
                        if took.iter().any(|r| r.is_ok()) {
                            asked.insert(id, (on, Instant::now()));
                        } else {
                            failed.insert(id, Instant::now());
                        }
                    }
                }
            }
            next = told.recv_timeout(more).ok();
        }
    }
    drop(sound);
    for w in watchers {
        let _ = w.Stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: &str, name: &str, le: bool, address: &str, connected: bool, kind: &'static str) -> (String, Found) {
        (id.into(), Found { id: id.into(), name: name.into(), le, address: address.into(), container: None, kind, connected })
    }

    #[test]
    fn connected_first_and_one_with_both_kinds_once() {
        let all: BTreeMap<_, _> = [f("a", "Mouse", true, "01", false, "mouse"), f("b", "Buds", true, "02", true, ""), f("c", "Buds", false, "02", false, "headphones"), f("d", "Zoo", false, "03", true, ""), f("e", " ", false, "04", true, "")].into();
        let got: Vec<_> = list(&all, |_| None).iter().map(|d| (d.id.clone(), d.connected, d.kind)).collect();
        assert_eq!(got, [("c".into(), true, "headphones"), ("d".to_string(), true, ""), ("a".into(), false, "mouse")]);
    }

    /// AirPods that were disconnected keep their Bluetooth link: a click is to connect them then.
    #[test]
    fn a_sound_device_is_connected_while_it_can_play() {
        let all: BTreeMap<_, _> = [f("a", "AirPods", false, "01", true, "headphones"), f("m", "Mouse", true, "02", true, "mouse")].into();
        let connected = |plays: bool| list(&all, |f| (f.id == "a").then_some(plays)).iter().map(|d| (d.id.clone(), d.connected)).collect::<Vec<_>>();
        assert_eq!(connected(true), [("a".to_string(), true), ("m".to_string(), true)]);
        assert_eq!(connected(false), [("m".to_string(), true), ("a".to_string(), false)]);
    }

    #[test]
    fn what_devices_say_they_are() {
        assert_eq!([own_name("Ann's AirPods - Find My"), own_name("Find My"), own_name("Mouse")], ["Ann's AirPods", "Find My", "Mouse"]);
        assert_eq!([kind_classic(4, 6), kind_classic(4, 1), kind_classic(4, 5), kind_classic(5, 0x20), kind_classic(5, 0x10), kind_classic(5, 2), kind_classic(2, 3)], ["headphones", "headphones", "speaker", "mouse", "keyboard", "gamepad", "phone"]);
        assert_eq!([kind_le(962), kind_le(961), kind_le(964), kind_le(0x0941), kind_le(192), kind_le(0)], ["mouse", "keyboard", "gamepad", "headphones", "watch", ""]);
    }

    #[test]
    fn what_the_widget_is_told() {
        let s = Snapshot { power: Power::On, known: true, devices: vec![Device { id: "x".into(), name: "Buds".into(), kind: "headphones", connected: true, battery: Some(80), can: true, busy: Some(false), failed: false }] };
        assert_eq!(s.json(), json!({ "power": "on", "known": true, "devices": [{ "id": "x", "name": "Buds", "kind": "headphones", "connected": true, "battery": 80, "can": true, "busy": "off", "failed": false }] }));
    }

    /// The devices of this PC (names left out): `cargo test -p deskboxes bluetooth_here -- --ignored --nocapture`.
    #[test]
    #[ignore = "looks at this PC's Bluetooth"]
    fn bluetooth_here() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        println!("power: {:?}", power(radio().as_ref()));
        let (send, receive) = channel();
        let w: Vec<_> = [false, true].into_iter().map(|le| watcher(le, &send).unwrap()).collect();
        let (mut all, mut left) = (BTreeMap::new(), 2);
        while left > 0 {
            match receive.recv_timeout(Duration::from_secs(20)).unwrap() {
                Told::Is(f) => drop(all.insert(f.id.clone(), f)),
                Told::All => left -= 1,
                _ => {}
            }
        }
        let (audio, parts) = (Audio::all().unwrap(), parts());
        for d in list(&all, |_| None) {
            println!("a {} (low energy {}): link {}, plays {:?}, address {}, container {}, can connect {}, battery {:?}", if d.kind.is_empty() { "device" } else { d.kind }, d.le, d.connected, Audio::plays(&audio, &d), !d.address.is_empty(), d.container.is_some(), audio.iter().any(|a| a.of(&d)), battery(&d, &parts));
        }
        for w in w {
            let _ = w.Stop();
        }
    }
}
