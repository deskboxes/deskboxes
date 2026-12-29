//! Quick controls: volume, the sound output, brightness, Windows' light or dark mode and USB
//! drives. Core Audio and the slower monitor and storage APIs have separate workers.

pub(super) mod sound;

use super::{
    data::{post_widget, Got},
    icons,
    motion::{in_view, list_stops, to_edge},
    win::{self, BUTTON, EDGE, HEADER, ICON, TEXT},
    Look, Part,
};
use crate::app::App;
use crate::scrollbar::{Bar, Track};
use deskboxes_core::{Rect, Widget};
use deskboxes_render::{self as r, Dc};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, RecvTimeoutError, Sender},
    Arc,
};
use std::time::{Duration, Instant};
use windows::core::{w, BOOL, BSTR, PCWSTR};
use windows::Win32::Devices::{DeviceAndDriverInstallation::*, Display::*};
use windows::Win32::Foundation::{CloseHandle, HANDLE, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::Win32::Media::Audio::{eMultimedia, eRender, Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::{
    Com::*,
    Ioctl::*,
    Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE},
    Variant::VARIANT,
    Wmi::*,
    IO::DeviceIoControl,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Slider {
    Volume,
    Brightness,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Drive {
    letter: char,
    label: String,
    instance: String,
}

impl Drive {
    fn id(&self) -> u64 {
        let mut h = DefaultHasher::new();
        (&self.instance, self.letter).hash(&mut h);
        h.finish()
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Audio {
    percent: u8,
    mute: bool,
}

pub(crate) enum Snapshot {
    Audio { value: Option<Audio>, outputs: sound::Outputs, seq: u64, failed: bool },
    Hardware { brightness: Option<u8>, drives: Vec<Drive>, seq: u64, message: Option<&'static str> },
}

enum AudioCommand {
    Volume(u64, u8),
    Mute,
    /// Play through this output (its ID).
    Output(String),
}

enum HardwareCommand {
    Brightness(u64, u8),
    Eject(Drive),
    /// Windows' light (true) or dark mode.
    Light(bool),
}

struct Workers {
    audio: Sender<AudioCommand>,
    hardware: Sender<HardwareCommand>,
    stop: Arc<AtomicBool>,
}

impl Drop for Workers {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(super) struct State {
    gen: u64,
    seq: u64,
    worker: Option<Workers>,
    volume: Option<Audio>,
    outputs: sound::Outputs,
    /// The widget that shows the outputs to choose from, in place of the sliders.
    open: Option<u32>,
    /// The slider held, or let go last.
    held: Option<(u32, Slider)>,
    brightness: Option<u8>,
    got_audio: bool,
    got_hardware: bool,
    drives: Vec<Drive>,
    pending: [Option<(u64, u8)>; 2],
    audio_failed: bool,
    hardware_message: Option<&'static str>,
}

impl State {
    pub(super) fn watch(&mut self, present: bool) {
        if present && self.worker.is_none() {
            self.gen += 1;
            let gen = self.gen;
            let (send_audio, receive_audio) = mpsc::channel();
            let (send_hardware, receive_hardware) = mpsc::channel();
            let stop = Arc::new(AtomicBool::new(false));
            self.worker = Some(Workers { audio: send_audio, hardware: send_hardware, stop: stop.clone() });
            #[cfg(debug_assertions)]
            if let Some(f) = std::env::var_os("DBX_CONTROLS") {
                std::thread::spawn(move || made_up(gen, f.into(), receive_audio, receive_hardware, &stop));
                return;
            }
            let stop_audio = stop.clone();
            std::thread::spawn(move || audio_worker(gen, receive_audio, &stop_audio));
            std::thread::spawn(move || hardware_worker(gen, receive_hardware, &stop));
        } else if !present && self.worker.is_some() {
            *self = Self { gen: self.gen + 1, ..Self::default() };
        }
    }

    pub(super) fn got(&mut self, gen: u64, snapshot: Snapshot) -> bool {
        if self.gen != gen {
            return false;
        }
        let (slider, seq) = match snapshot {
            Snapshot::Audio { value, outputs, seq, failed } => {
                self.volume = value;
                self.outputs = outputs;
                // (Nothing to choose any more: a headset unplugged.)
                self.open = self.open.filter(|_| self.outputs.choice().is_some());
                self.got_audio = true;
                self.audio_failed = failed;
                (Slider::Volume, seq)
            }
            Snapshot::Hardware { brightness, drives, seq, message } => {
                self.brightness = brightness;
                self.drives = drives;
                self.got_hardware = true;
                self.hardware_message = message;
                (Slider::Brightness, seq)
            }
        };
        let pending = &mut self.pending[slider as usize];
        if pending.is_some_and(|(id, _)| id <= seq) {
            *pending = None;
        }
        true
    }

    fn set(&mut self, slider: Slider, value: u8) -> bool {
        let Some(worker) = &self.worker else { return false };
        if self.percent(slider) == Some(value) {
            return false;
        }
        self.seq += 1;
        let sent = match slider {
            Slider::Volume => worker.audio.send(AudioCommand::Volume(self.seq, value)).is_ok(),
            Slider::Brightness => worker.hardware.send(HardwareCommand::Brightness(self.seq, value)).is_ok(),
        };
        if sent {
            self.pending[slider as usize] = Some((self.seq, value));
        }
        sent
    }

    /// What did not go through, said at the bottom.
    fn message(&self) -> Option<&'static str> {
        self.hardware_message.or(self.audio_failed.then_some("wControlFailed"))
    }

    fn percent(&self, slider: Slider) -> Option<u8> {
        self.pending[slider as usize].map(|(_, p)| p).or_else(|| match slider {
            Slider::Volume => self.volume.map(|a| a.percent),
            Slider::Brightness => self.brightness,
        })
    }
}

struct Com;
impl Com {
    fn init() -> Option<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()? };
        Some(Self)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn audio_endpoint(enumerator: &IMMDeviceEnumerator) -> Option<IAudioEndpointVolume> {
    unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?.Activate(CLSCTX_ALL, None).ok() }
}

fn audio_status(endpoint: &IAudioEndpointVolume) -> Option<Audio> {
    unsafe {
        let volume = endpoint.GetMasterVolumeLevelScalar().ok()?;
        let mute = endpoint.GetMute().ok()?.as_bool();
        Some(Audio { percent: (volume * 100.0).round().clamp(0.0, 100.0) as u8, mute })
    }
}

/// How long the widget says that a change to the sound did not go through.
const FAILED: Duration = Duration::from_secs(5);

fn audio_worker(gen: u64, receive: Receiver<AudioCommand>, stop: &AtomicBool) {
    let com = Com::init();
    let enumerator: Option<IMMDeviceEnumerator> = com.as_ref().and_then(|_| unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() });
    let watch = enumerator.as_ref().map(sound::Watch::new);
    let mut outputs = sound::Outputs::default();
    let mut previous: Option<(Option<Audio>, u64, bool, sound::Outputs)> = None;
    let mut seq = 0;
    let mut failed: Option<Instant> = None;
    let mut commands = Ok(None);
    while !stop.load(Ordering::Acquire) {
        let Ok(first) = commands else { break };
        let mut endpoint = enumerator.as_ref().and_then(audio_endpoint);
        let (mut volume, mut toggle, mut output, mut asked) = (None, false, None, false);
        for command in first.into_iter().chain(receive.try_iter()) {
            if stop.load(Ordering::Acquire) {
                return;
            }
            asked = true;
            match command {
                AudioCommand::Volume(id, value) => volume = Some((id, value)),
                AudioCommand::Mute => toggle = !toggle,
                AudioCommand::Output(id) => output = Some(id),
            }
        }
        let mut done = true;
        if let Some((id, percent)) = volume {
            seq = id;
            done &= endpoint.as_ref().is_some_and(|e| unsafe { e.SetMasterVolumeLevelScalar(f32::from(percent) / 100.0, std::ptr::null()).is_ok() });
        }
        if toggle {
            done &= endpoint.as_ref().is_some_and(|e| unsafe { e.GetMute().is_ok_and(|mute| e.SetMute(!mute.as_bool(), std::ptr::null()).is_ok()) });
        }
        if let Some(id) = &output {
            done &= enumerator.as_ref().is_some_and(|e| sound::choose(e, id));
            endpoint = enumerator.as_ref().and_then(audio_endpoint);
        }
        if asked {
            failed = (!done).then(Instant::now);
        }
        if let Some(e) = enumerator.as_ref().filter(|_| watch.as_ref().is_some_and(sound::Watch::changed) || output.is_some()) {
            outputs = sound::Outputs::read(e);
        }
        let state = (endpoint.as_ref().and_then(audio_status), seq, failed.is_some_and(|t| t.elapsed() < FAILED), outputs.clone());
        if previous.as_ref() != Some(&state) {
            let (value, seq, failed, outputs) = state.clone();
            previous = Some(state);
            post_widget(Got::Controls(gen, Snapshot::Audio { value, outputs, seq, failed }));
        }
        commands = receive.recv_timeout(Duration::from_millis(450)).map(Some).or_else(|e| match e {
            RecvTimeoutError::Timeout => Ok(None),
            RecvTimeoutError::Disconnected => Err(e),
        });
    }
}

fn wmi() -> Option<IWbemServices> {
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
        let services = locator.ConnectServer(&BSTR::from("ROOT\\WMI"), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None).ok()?;
        CoSetProxyBlanket(&services, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)
            .ok()?;
        Some(services)
    }
}

fn first_wmi(services: &IWbemServices, query: &str) -> Option<IWbemClassObject> {
    unsafe {
        let results = services.ExecQuery(&BSTR::from("WQL"), &BSTR::from(query), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None).ok()?;
        let mut objects = [None];
        let mut returned = 0;
        results.Next(750, &mut objects, &mut returned).ok().ok()?;
        objects[0].take()
    }
}

struct Panel {
    services: IWbemServices,
    path: BSTR,
    input: IWbemClassObject,
}

impl Panel {
    fn open() -> Option<Self> {
        let services = wmi()?;
        let methods = first_wmi(&services, "SELECT * FROM WmiMonitorBrightnessMethods WHERE Active = TRUE")?;
        unsafe {
            let mut path = VARIANT::default();
            methods.Get(w!("__PATH"), 0, &mut path, None, None).ok()?;
            let path = BSTR::try_from(&path).ok()?;
            let mut class = None;
            services.GetObject(&BSTR::from("WmiMonitorBrightnessMethods"), WBEM_GENERIC_FLAG_TYPE(0), None, Some(&mut class), None).ok()?;
            let mut signature = None;
            class?.GetMethod(w!("WmiSetBrightness"), 0, &mut signature, std::ptr::null_mut()).ok()?;
            let input = signature?.SpawnInstance(0).ok()?;
            input.Put(w!("Timeout"), 0, &VARIANT::from(0i32), 0).ok()?;
            Some(Self { services, path, input })
        }
    }

    fn read(&self) -> Option<u8> {
        let object = first_wmi(&self.services, "SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active = TRUE")?;
        let mut value = VARIANT::default();
        unsafe { object.Get(w!("CurrentBrightness"), 0, &mut value, None, None).ok()? };
        let number = u32::try_from(&value).ok().or_else(|| i32::try_from(&value).ok().map(|n| n.max(0) as u32))?;
        Some(number.min(100) as u8)
    }

    fn set(&self, percent: u8) -> Option<()> {
        unsafe {
            self.input.Put(w!("Brightness"), 0, &VARIANT::from(percent), 0).ok()?;
            let mut output = None;
            self.services
                .ExecMethod(&self.path, &BSTR::from("WmiSetBrightness"), WBEM_GENERIC_FLAG_TYPE(0), None, &self.input, Some(&mut output), None)
                .ok()?;
            if let Some(output) = output {
                let mut value = VARIANT::default();
                output.Get(w!("ReturnValue"), 0, &mut value, None, None).ok()?;
                if u32::try_from(&value).ok()? != 0 {
                    return None;
                }
            }
        }
        Some(())
    }
}

struct Physical(Vec<PHYSICAL_MONITOR>);
impl Drop for Physical {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyPhysicalMonitors(&self.0);
        }
    }
}

struct Ddc {
    monitors: Physical,
    index: usize,
    min: u32,
    max: u32,
}

impl Ddc {
    fn open() -> Option<(Self, u8)> {
        unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
            unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) }.push(monitor);
            BOOL(1)
        }
        let mut handles = Vec::new();
        unsafe {
            let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&mut handles as *mut Vec<HMONITOR> as isize));
        }
        for monitor in handles {
            let mut count = 0;
            if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count) }.is_err() || count == 0 {
                continue;
            }
            let mut monitors = vec![PHYSICAL_MONITOR::default(); count as usize];
            if unsafe { GetPhysicalMonitorsFromHMONITOR(monitor, &mut monitors) }.is_err() {
                continue;
            }
            let monitors = Physical(monitors);
            if let Some((index, (min, current, max))) =
                monitors.0.iter().enumerate().find_map(|(i, m)| Self::range(m.hPhysicalMonitor).map(|range| (i, range)))
            {
                let value = Self::percent(min, current, max);
                return Some((Self { monitors, index, min, max }, value));
            }
        }
        None
    }

    fn range(handle: HANDLE) -> Option<(u32, u32, u32)> {
        let (mut min, mut cur, mut max) = (0, 0, 0);
        let ok = unsafe { GetMonitorBrightness(handle, &mut min, &mut cur, &mut max) };
        (ok != 0 && max > min).then_some((min, cur, max))
    }

    fn percent(min: u32, current: u32, max: u32) -> u8 {
        ((u64::from(current.clamp(min, max) - min) * 100 + u64::from(max - min) / 2) / u64::from(max - min)) as u8
    }

    fn read(&mut self) -> Option<u8> {
        let (min, current, max) = Self::range(self.monitors.0[self.index].hPhysicalMonitor)?;
        (self.min, self.max) = (min, max);
        Some(Self::percent(min, current, max))
    }

    fn set(&self, value: u8) -> Option<()> {
        let raw = self.min + ((u64::from(self.max - self.min) * u64::from(value) + 50) / 100) as u32;
        (unsafe { SetMonitorBrightness(self.monitors.0[self.index].hPhysicalMonitor, raw) } != 0).then_some(())
    }
}

enum Backlight {
    Internal(Panel),
    External(Ddc),
}

impl Backlight {
    fn detect(has_com: bool) -> Option<(Self, u8)> {
        if let Some((panel, value)) = has_com.then(Panel::open).flatten().and_then(|p| p.read().map(|value| (p, value))) {
            return Some((Self::Internal(panel), value));
        }
        Ddc::open().map(|(ddc, value)| (Self::External(ddc), value))
    }

    fn read(&mut self) -> Option<u8> {
        match self {
            Self::Internal(panel) => panel.read(),
            Self::External(ddc) => ddc.read(),
        }
    }

    fn set(&self, value: u8) -> Option<()> {
        match self {
            Self::Internal(panel) => panel.set(value),
            Self::External(ddc) => ddc.set(value),
        }
    }
}

struct Volume(HANDLE);
impl Drop for Volume {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn from_wide(text: &[u16]) -> String {
    String::from_utf16_lossy(&text[..text.iter().position(|&n| n == 0).unwrap_or(text.len())])
}

fn open_disk(path: PCWSTR) -> Option<Volume> {
    unsafe { CreateFileW(path, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok().map(Volume) }
}

fn query_storage<T>(handle: HANDLE, code: u32, query: Option<STORAGE_PROPERTY_QUERY>, output: &mut T) -> Option<u32> {
    let mut returned = 0;
    unsafe {
        DeviceIoControl(
            handle,
            code,
            query.as_ref().map(|q| (q as *const STORAGE_PROPERTY_QUERY).cast()),
            query.as_ref().map_or(0, |_| size_of::<STORAGE_PROPERTY_QUERY>() as u32),
            Some((output as *mut T).cast()),
            size_of::<T>() as u32,
            Some(&mut returned),
            None,
        )
        .ok()?;
    }
    Some(returned)
}

fn disk_number(handle: HANDLE) -> Option<u32> {
    let mut number = STORAGE_DEVICE_NUMBER::default();
    let returned = query_storage(handle, IOCTL_STORAGE_GET_DEVICE_NUMBER, None, &mut number)?;
    (returned as usize >= size_of::<STORAGE_DEVICE_NUMBER>()).then_some(number.DeviceNumber)
}

fn usb_disk(handle: HANDLE) -> bool {
    let query = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceProperty, QueryType: PropertyStandardQuery, ..Default::default() };
    let mut buffer = [0u32; 256];
    query_storage(handle, IOCTL_STORAGE_QUERY_PROPERTY, Some(query), &mut buffer).is_some_and(|size| {
        size as usize >= size_of::<STORAGE_DEVICE_DESCRIPTOR>()
            && unsafe { (*buffer.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>()).BusType } == BusTypeUsb
    })
}

struct Devices(HDEVINFO);
impl Drop for Devices {
    fn drop(&mut self) {
        unsafe {
            let _ = SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}

fn ejectable_node(mut node: u32) -> Option<(u32, String)> {
    // Stay on the disk's own branch. The first removable node on the USB bus
    // represents this device, before any upstream hub or controller.
    for _ in 0..8 {
        let mut id = [0u16; 512];
        if unsafe { CM_Get_Device_IDW(node, &mut id, 0) } != CR_SUCCESS {
            return None;
        }
        let id = from_wide(&id);
        if id.starts_with("USB\\ROOT_HUB") {
            return None;
        }
        let mut caps = 0u32;
        let mut size = size_of::<u32>() as u32;
        let result =
            unsafe { CM_Get_DevNode_Registry_PropertyW(node, CM_DRP_CAPABILITIES, None, Some((&mut caps as *mut u32).cast()), &mut size, 0) };
        if (id.starts_with("USB\\VID_") || id.starts_with("USBSTOR\\")) && result == CR_SUCCESS && caps & CM_DEVCAP_REMOVABLE.0 != 0 {
            return Some((node, id));
        }
        let mut parent = 0;
        if unsafe { CM_Get_Parent(&mut parent, node, 0) } != CR_SUCCESS {
            return None;
        }
        // Never climb past the disk's first physical USB device, even if it is not ejectable.
        if id.starts_with("USB\\VID_") && !id.split('\\').nth(1).is_some_and(|p| p.contains("&MI_")) {
            return None;
        }
        node = parent;
    }
    None
}

fn usb_nodes() -> HashMap<u32, (u32, String)> {
    let mut nodes = HashMap::new();
    unsafe {
        let Ok(set) = SetupDiGetClassDevsW(Some(&GUID_DEVINTERFACE_DISK), PCWSTR::null(), None, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT) else {
            return nodes;
        };
        let set = Devices(set);
        for index in 0.. {
            let mut iface = SP_DEVICE_INTERFACE_DATA { cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInterfaces(set.0, None, &GUID_DEVINTERFACE_DISK, index, &mut iface).is_err() {
                break;
            }
            let mut size = 0;
            let _ = SetupDiGetDeviceInterfaceDetailW(set.0, &iface, None, 0, Some(&mut size), None);
            if size < size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32 || size > 65536 {
                continue;
            }
            let mut storage = vec![0u32; (size as usize).div_ceil(4)];
            let detail = storage.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            let mut device = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            if SetupDiGetDeviceInterfaceDetailW(set.0, &iface, Some(detail), size, None, Some(&mut device)).is_err() {
                continue;
            }
            let path = PCWSTR(std::ptr::addr_of!((*detail).DevicePath).cast());
            let Some(disk) = open_disk(path) else { continue };
            if usb_disk(disk.0) {
                if let (Some(disk), Some(node)) = (disk_number(disk.0), ejectable_node(device.DevInst)) {
                    nodes.insert(disk, node);
                }
            }
        }
    }
    nodes
}

fn drives() -> Vec<(Drive, u32)> {
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    let disks = usb_nodes();
    if disks.is_empty() {
        return Vec::new();
    }
    let mask = unsafe { GetLogicalDrives() };
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
    let system_path = wide(&format!(r"\\.\{system}"));
    let system_disk = open_disk(PCWSTR(system_path.as_ptr())).and_then(|v| disk_number(v.0));
    (0..26)
        .filter(|i| mask & (1 << i) != 0)
        .filter_map(|i| {
            let letter = char::from(b'A' + i as u8);
            if system.eq_ignore_ascii_case(&format!("{letter}:")) {
                return None;
            }
            let root = wide(&format!("{letter}:\\"));
            let root = PCWSTR(root.as_ptr());
            if !matches!(unsafe { GetDriveTypeW(root) }, DRIVE_REMOVABLE | DRIVE_FIXED) {
                return None;
            }
            let path = wide(&format!(r"\\.\{letter}:"));
            let volume = open_disk(PCWSTR(path.as_ptr()))?;
            let disk = disk_number(volume.0)?;
            if Some(disk) == system_disk {
                return None;
            }
            let (node, instance) = disks.get(&disk)?;
            let mut label = [0u16; 261];
            unsafe {
                let _ = GetVolumeInformationW(root, Some(&mut label), None, None, None, None);
            }
            Some((Drive { letter, label: from_wide(&label), instance: instance.clone() }, *node))
        })
        .collect()
}

fn eject(drive: &Drive) -> bool {
    // Resolve the current device again so a drive letter reused while the widget
    // was open cannot eject a different drive. No handles survive the scan.
    let Some((_, node)) = drives().into_iter().find(|(now, _)| now.letter == drive.letter && now.instance == drive.instance) else {
        return false;
    };
    let mut veto = PNP_VetoTypeUnknown;
    let mut name = [0u16; 512];
    // PnP asks the mounted filesystem and drivers for safe removal. A veto
    // leaves the volume mounted; there is no forced dismount or retry.
    unsafe { CM_Request_Device_EjectW(node, Some(&mut veto), Some(&mut name), 0) == CR_SUCCESS }
}

fn hardware_worker(gen: u64, receive: Receiver<HardwareCommand>, stop: &AtomicBool) {
    let com = Com::init();
    let mut backlight: Option<Backlight> = None;
    let mut value = None;
    let mut list = Vec::new();
    let mut message = None;
    let mut prior = None;
    let mut scanned = None;
    let mut seq = 0;
    let mut commands = Ok(None);
    while !stop.load(Ordering::Acquire) {
        let Ok(first) = commands else { break };
        let mut brightness = None;
        let mut ejected = false;
        for command in first.into_iter().chain(receive.try_iter()) {
            if stop.load(Ordering::Acquire) {
                return;
            }
            match command {
                HardwareCommand::Brightness(id, percent) => brightness = Some((id, percent)),
                HardwareCommand::Eject(drive) => {
                    let ok = eject(&drive);
                    message = (!ok).then_some("wEjectFailed");
                    ejected |= ok;
                }
                HardwareCommand::Light(light) => {
                    let ok = deskboxes_shell::reg::set_light_mode(light).is_ok();
                    message = (!ok).then_some("wControlFailed");
                    if ok {
                        // (Every window is told, and answers: the sliders do not wait for that.)
                        std::thread::spawn(deskboxes_shell::reg::tell_light_mode);
                    }
                }
            }
        }
        if let Some((id, percent)) = brightness {
            seq = id;
            if backlight.as_ref().and_then(|b| b.set(percent)).is_some() {
                value = Some(percent);
                message = None;
            } else {
                message = Some("wControlFailed");
            }
        }
        if ejected || scanned.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(5)) {
            list = drives().into_iter().map(|(drive, _)| drive).collect();
            // Avoid reading the bus immediately after a slider write.
            if brightness.is_none() {
                value = backlight.as_mut().and_then(Backlight::read);
                if value.is_none() {
                    let probe = Backlight::detect(com.is_some());
                    (backlight, value) = probe.map_or((None, None), |(light, value)| (Some(light), Some(value)));
                }
            }
            scanned = Some(Instant::now());
        }
        let state = (value, list.clone(), seq, message);
        if prior.as_ref() != Some(&state) {
            prior = Some(state);
            post_widget(Got::Controls(gen, Snapshot::Hardware { brightness: value, drives: list.clone(), seq, message }));
        }

        commands = receive.recv_timeout(Duration::from_secs(1)).map(Some).or_else(|e| match e {
            RecvTimeoutError::Timeout => Ok(None),
            RecvTimeoutError::Disconnected => Err(e),
        });
    }
}

/// (Tests: a PC made up in the file `f`, read again when it changes. What is clicked is done there
/// only: {"volume", "mute", "brightness", "outputs": [[name, worn]], "now", "drives": [[letter, label]], "message"}.)
#[cfg(debug_assertions)]
fn made_up(gen: u64, f: std::path::PathBuf, audio: Receiver<AudioCommand>, hardware: Receiver<HardwareCommand>, stop: &AtomicBool) {
    let (mut read, mut v, mut seqs) = (String::new(), serde_json::Value::Null, [0, 0]);
    while !stop.load(Ordering::Acquire) {
        let new = std::fs::read_to_string(&f).unwrap_or_default();
        let mut changed = new != read;
        if changed {
            v = serde_json::from_str(&new).unwrap_or_default();
            read = new;
        }
        for c in audio.try_iter() {
            changed = true;
            match c {
                AudioCommand::Volume(id, p) => (seqs[0], v["volume"]) = (id, p.into()),
                AudioCommand::Mute => v["mute"] = (v["mute"] != true).into(),
                AudioCommand::Output(id) => v["now"] = id.parse::<u64>().unwrap_or(0).into(),
            }
        }
        for c in hardware.try_iter() {
            changed = true;
            match c {
                HardwareCommand::Brightness(id, p) => (seqs[1], v["brightness"]) = (id, p.into()),
                HardwareCommand::Eject(d) => v["drives"].as_array_mut().into_iter().for_each(|a| a.retain(|x| x[0] != d.letter.to_string())),
                HardwareCommand::Light(_) => {}
            }
        }
        if changed {
            let text = |x: &serde_json::Value| x.as_str().unwrap_or_default().to_string();
            let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
            let outputs = sound::Outputs {
                list: list("outputs").iter().enumerate().map(|(i, o)| sound::Output { id: i.to_string(), name: text(&o[0]), worn: o[1] == true }).collect(),
                now: v["now"].as_u64().map(|n| n as usize),
            };
            let value = v["volume"].as_u64().map(|p| Audio { percent: p as u8, mute: v["mute"] == true });
            post_widget(Got::Controls(gen, Snapshot::Audio { value, outputs, seq: seqs[0], failed: v["message"] == "failed" }));
            let drives = list("drives").iter().map(|d| Drive { letter: text(&d[0]).chars().next().unwrap_or('E'), label: text(&d[1]), instance: text(&d[0]) }).collect();
            let message = (v["message"] == "eject").then_some("wEjectFailed");
            post_widget(Got::Controls(gen, Snapshot::Hardware { brightness: v["brightness"].as_u64().map(|b| b as u8), drives, seq: seqs[1], message }));
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// The heights of the rows: as high as there is room for, and no lower than Windows' compact ones.
const ROW: (f32, f32) = (32.0, 50.0);
/// A row of a list with more in it, and the line over one.
const LIST_ROW: f32 = 40.0;
const LABEL: f32 = 28.0;

/// What is under the sliders, or in their place while the outputs are chosen from.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Item {
    /// What the rows under it are.
    Label(&'static str),
    /// The output in use; clicked, the others show.
    Now(usize),
    Output(usize),
    Drive(usize),
    /// What did not go through.
    Message(&'static str),
}

/// Where everything in the widget is, in its own coordinates: also used to hit-test and to drag a
/// slider's thumb.
#[derive(Debug)]
struct Plan {
    rc: Rect,
    /// How high a slider's row is (0: the outputs are in their place).
    row: f32,
    gap: f32,
    sliders: usize,
    items: Vec<(Item, f32)>,
    /// In the style Glass: a title over each slider, an icon at each of its ends.
    glass: bool,
}

/// A title and its slider on glass: how high, and where the slider's middle is in that.
const SECTION: (f32, f32) = (53.0, 36.0);

impl Plan {
    fn small(rc: Rect) -> bool {
        rc.w < 200.0
    }

    /// Room for lists: every output shows, there is nothing to open.
    fn large(rc: Rect) -> bool {
        rc.h > 280.0
    }

    /// `sliders`: how many there are. `open`: the outputs show in their place.
    fn new(rc: Rect, sliders: usize, open: bool, what: Vec<Item>) -> Plan {
        let gap = if Self::small(rc) { 2.0 } else { 4.0 };
        let all = (if open { 0 } else { sliders } + what.len()).max(1) as f32;
        let of = |rows: f32| (rc.h - HEADER - EDGE + gap) / rows - gap;
        // (Three fit in the smallest widget, also with its roundest corners: a little lower there.)
        let least = ROW.0.min(of(3.0));
        let fit = of(all).clamp(least, ROW.1);
        let (row, item) = if Self::large(rc) || open { (ROW.1, if Self::small(rc) { least } else { LIST_ROW }) } else { (fit, fit) };
        let items = what.into_iter().map(|i| (i, if matches!(i, Item::Label(_)) { LABEL } else { item })).collect();
        Plan { rc, row: if open { 0.0 } else { row }, gap, sliders, items, glass: false }
    }

    /// The same as the style Glass has it.
    fn on_glass(mut self) -> Plan {
        if self.row > 0.0 {
            self.glass = true;
            let (left, n) = (self.view().h, self.items.len().max(1) as f32);
            if !Plan::large(self.rc) {
                self.items.iter_mut().for_each(|i| i.1 = (left / n).max(28.0));
            }
        }
        self
    }

    fn slider_row(&self, i: usize) -> Rect {
        if self.glass {
            return Rect::new(0.0, 8.0 + i as f32 * SECTION.0, self.rc.w, SECTION.0);
        }
        Rect::new(0.0, HEADER + i as f32 * (self.row + self.gap), self.rc.w, self.row)
    }

    /// The icon before a slider: the speaker mutes.
    fn slider_button(&self, i: usize) -> Rect {
        let at = self.slider_row(i);
        if self.glass {
            return Rect::new(EDGE - 4.0, at.y + SECTION.1 - 12.0, 24.0, 24.0);
        }
        let h = at.h.min(BUTTON);
        Rect::new(ICON - BUTTON / 2.0, at.y + (at.h - h) / 2.0, BUTTON, h)
    }

    /// The slider itself (its thumb never leaves it); the value stands after it where there is room.
    fn slider(&self, i: usize) -> Rect {
        let at = self.slider_row(i);
        if self.glass {
            let x = EDGE + 25.0;
            return Rect::new(x, at.y + SECTION.1 - 12.0, self.rc.w - 2.0 * x, 24.0);
        }
        let x = TEXT + 4.0;
        let right = self.rc.w - EDGE - if Self::small(self.rc) { 0.0 } else { 40.0 };
        let h = at.h.min(BUTTON);
        Rect::new(x, at.y + (at.h - h) / 2.0, right - x, h)
    }

    /// Where the items show.
    fn view(&self) -> Rect {
        let y = if self.row > 0.0 { self.slider_row(self.sliders).y } else { HEADER };
        // (A list of tiles goes on to where tiles end, also where it is cut off.)
        Rect::new(0.0, y, self.rc.w, self.rc.h - if self.tiles() { win::TILE } else { EDGE } - y)
    }

    /// There are outputs to choose from: a list of tiles.
    fn tiles(&self) -> bool {
        self.items.iter().any(|i| matches!(i.0, Item::Output(_)))
    }

    fn stops(&self) -> Vec<f32> {
        // (The rows touch: the gap belongs to those before it.)
        list_stops(self.items.iter().map(|(_, h)| *h), self.view().h)
    }

    /// The item `i` with nothing scrolled.
    fn item(&self, i: usize) -> Rect {
        let y = self.view().y + self.items[..i].iter().map(|(_, h)| h).sum::<f32>();
        // (One of the outputs is filled: a tile. The others only while pointed at.)
        let x = if matches!(self.items[i].0, Item::Output(_)) { win::TILE } else { 4.0 };
        // (They end before the scroll bar; it lies on tiles.)
        let bar = if !self.tiles() && self.stops().len() > 1 { win::BAR_ROOM } else { 0.0 };
        Rect::new(x, y, self.rc.w - 2.0 * x - bar, self.items[i].1)
    }
}

/// The icon button at the header's right.
fn mode_rect(rc: Rect) -> Rect {
    win::head_button(rc, 0)
}

/// Back from the outputs, in the place of the widget's own icon.
fn back_rect() -> Rect {
    Rect::new(ICON - BUTTON / 2.0, (HEADER - BUTTON) / 2.0, BUTTON, BUTTON)
}

fn eject_rect(row: Rect) -> Rect {
    Rect::new(row.right() + 4.0 - EDGE + 6.0 - BUTTON, row.y + (row.h - BUTTON) / 2.0, BUTTON, BUTTON)
}

/// How long the outputs take to show (and to give way again), and a thumb to be held or let go
/// (WinUI's `ControlNormalAnimationDuration`).
const OPEN_S: f32 = crate::pace::LARGE;
/// How far they come from: from the left, and what was there comes back from the right. (As the pages of
/// Windows' quick settings, measured.)
const SLIDE: f32 = 20.0;

impl App {
    fn control_plan(&self, id: u32, rc: Rect) -> Plan {
        let plan = self.control_plan_now(id, rc);
        if self.widget_by_id(id).is_some_and(super::is_glass) { plan.on_glass() } else { plan }
    }

    fn control_plan_now(&self, id: u32, rc: Rect) -> Plan {
        let state = &self.wid.controls;
        let sliders = 1 + usize::from(state.brightness.is_some());
        let (outputs, large) = (&state.outputs, Plan::large(rc));
        let all = || (0..outputs.list.len()).map(Item::Output);
        if state.open == Some(id) && !large {
            return Plan::new(rc, sliders, true, all().collect());
        }
        let mut what: Vec<Item> = state.message().map(Item::Message).into_iter().collect();
        // (A drive comes to be taken out again: before the output, which is always there.)
        let drives = (0..state.drives.len()).map(Item::Drive);
        if large {
            if !state.drives.is_empty() {
                what.push(Item::Label("wDrives"));
                what.extend(drives);
            }
            if !outputs.list.is_empty() {
                what.push(Item::Label("wOutput"));
                what.extend(all());
            }
        } else if what.is_empty() {
            what.extend(drives);
            what.extend(outputs.now.map(Item::Now));
        }
        Plan::new(rc, sliders, false, what)
    }

    /// How far its list is scrolled as drawn now.
    fn control_off(&self, id: u32, plan: &Plan) -> f32 {
        self.scrolled(id, plan.stops().pop().unwrap_or(0.0))
    }

    pub(super) fn controls_track(&self, w: &Widget, rc: Rect) -> Option<Track> {
        let plan = self.control_plan(w.id, rc);
        let (view, max) = (plan.view(), plan.stops().pop()?);
        Track::right(win::bar_edge(rc, plan.tiles()), view.y, view.h, view.h, max, self.scrolled(w.id, max))
    }

    /// The outputs to choose from shown in widget `w`, or what they took the place of.
    fn outputs_show(&mut self, w: &Widget, show: bool) {
        self.wid.controls.open = show.then_some(w.id);
        let (width, height) = super::inner_dims(w);
        let plan = self.control_plan(w.id, Rect::new(0.0, 0.0, width, height));
        // (The one in use is in sight.)
        let now = self.wid.controls.outputs.now.filter(|i| show && *i < plan.items.len());
        let at = now.map_or(0.0, |i| plan.item(i).bottom() - plan.view().bottom());
        self.wid.scroll.entry(w.id).or_default().go(at.clamp(0.0, plan.stops().pop().unwrap_or(0.0)), 0.0);
        if self.moves(w) {
            self.anim_start(w.id, "outputs", OPEN_S);
        }
        self.widget_redraw();
    }

    /// The wheel over the list, a row a notch.
    pub(super) fn controls_wheel(&mut self, w: &Widget, notches: f32) -> bool {
        let (width, height) = super::inner_dims(w);
        let plan = self.control_plan(w.id, Rect::new(0.0, 0.0, width, height));
        self.wheel_rows(w.id, notches, &plan.stops(), LIST_ROW)
    }

    pub(super) fn controls_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        let mut parts = vec![];
        let state = &self.wid.controls;
        let plan = self.control_plan(w.id, rc);
        if plan.row > 0.0 {
            parts.push((mode_rect(rc), Part::Tool(1)));
            if state.volume.is_some() {
                parts.push((plan.slider_button(0), Part::Tool(0)));
            }
            for (i, slider) in [Slider::Volume, Slider::Brightness].into_iter().enumerate() {
                if state.percent(slider).is_some() {
                    parts.push((plan.slider(i), Part::Slider(slider)));
                }
            }
        } else {
            parts.push((back_rect(), Part::Tool(2)));
        }
        let (view, off) = (to_edge(plan.view(), plan.rc.h), self.control_off(w.id, &plan));
        for (i, (item, _)) in plan.items.iter().enumerate() {
            let row = plan.item(i).offset(0.0, -off);
            let (at, part) = match *item {
                Item::Now(_) if state.outputs.choice().is_some() => (row, Part::Tool(2)),
                Item::Output(i) => (row, Part::Output(state.outputs.list[i].key())),
                Item::Drive(i) => (eject_rect(row), Part::Drive(state.drives[i].id())),
                _ => continue,
            };
            if let Some(at) = in_view(at, view) {
                parts.push((at, part));
            }
        }
        parts
    }

    /// A slider is held at `x`, or was just let go there. (`widget`: where the widget's inside is.)
    pub(super) fn control_slide(&mut self, id: u32, slider: Slider, widget: Rect, x: f32) {
        let plan = self.control_plan(id, Rect::new(0.0, 0.0, widget.w, widget.h));
        let value = (win::slider_value(plan.slider(slider as usize), x - widget.x) * 100.0).round() as u8;
        if self.wid.controls.set(slider, value) {
            self.widget_redraw();
        }
    }

    /// A slider's thumb is held, or let go: its dot gets smaller, and larger again.
    pub(super) fn control_held(&mut self, id: u32, slider: Slider) {
        self.wid.controls.held = Some((id, slider));
        if self.widget_by_id(id).cloned().is_some_and(|w| self.moves(&w)) {
            self.anim_start(id, "thumb", crate::pace::NORMAL);
        }
        self.widget_redraw();
    }

    pub(super) fn controls_click(&mut self, w: &Widget, part: Part) {
        if part == Part::Tool(2) {
            return self.outputs_show(w, self.wid.controls.open != Some(w.id));
        }
        let Some(worker) = &self.wid.controls.worker else { return };
        match part {
            Part::Tool(0) => {
                let _ = worker.audio.send(AudioCommand::Mute);
            }
            Part::Tool(1) => {
                let _ = worker.hardware.send(HardwareCommand::Light(!self.light));
            }
            Part::Output(key) => {
                if let Some(output) = self.wid.controls.outputs.list.iter().find(|o| o.key() == key) {
                    let _ = worker.audio.send(AudioCommand::Output(output.id.clone()));
                }
                if self.wid.controls.open == Some(w.id) {
                    self.outputs_show(w, false);
                }
            }
            Part::Drive(id) => {
                if let Some(drive) = self.wid.controls.drives.iter().find(|d| d.id() == id) {
                    let _ = worker.hardware.send(HardwareCommand::Eject(drive.clone()));
                }
            }
            _ => {}
        }
    }

    /// What its icons without words do.
    pub(super) fn controls_tip(&self, part: Part) -> Option<&'static str> {
        Some(match part {
            Part::Tool(0) => if self.wid.controls.volume?.mute { "wUnmute" } else { "wMute" },
            Part::Tool(1) => if self.light { "wDarkOn" } else { "wDarkOff" },
            Part::Drive(_) => "wEject",
            _ => return None,
        })
    }

    /// Sound and display, each its title over a slider with a small and a large sign at its ends.
    fn paint_glass_sliders(&self, dc: &Dc, w: &Widget, plan: &Plan, look: &Look) -> r::R<()> {
        let state = &self.wid.controls;
        let mode = mode_rect(plan.rc);
        let dark = !self.light;
        r::fill_round(dc, super::rf(mode.inflate(-3.0)), mode.h / 2.0 - 3.0, if dark && !look.light { r::rgba(255, 255, 255, 1.0) } else { super::gfx::alpha(look.fg, 0.10 + 0.06 * self.widget_hot(w.id, Part::Tool(1))) })?;
        let (mx, my) = (mode.x + mode.w / 2.0, mode.y + mode.h / 2.0);
        super::gfx::scaled(dc, mx, my, 0.76, 0.76, || self.icon(dc, if dark { &icons::MOON_ON } else { &icons::MOON }, mx, my, if dark && look.mono && !look.light { r::rgba(0x1C, 0x1C, 0x1E, 1.0) } else if dark { r::rgba(0x5E, 0x5C, 0xE6, 1.0) } else { look.fg }))?;
        for (i, slider) in [Slider::Volume, Slider::Brightness].into_iter().enumerate().take(plan.sliders) {
            let (row, at) = (plan.slider_row(i), plan.slider(i));
            let (cy, title) = (at.y + at.h / 2.0, if i == 0 { "wSound" } else { "wScreen" });
            self.text(dc, self.widget_label(title), super::gfx::Face::Text, 13.0, 600, EDGE, row.y + 18.0, 0.0, mode.x - EDGE - 8.0, look.fg)?;
            let mute = i == 0 && state.volume.is_some_and(|v| v.mute);
            let ends = if i == 0 { (if mute { &icons::SPEAKER_MUTE } else { &icons::SPEAKER_0 }, &icons::SPEAKER_2) } else { (&icons::BRIGHTNESS, &icons::BRIGHTNESS) };
            let quiet = super::gfx::alpha(look.fg, 0.72);
            if i == 0 {
                self.win_row(dc, plan.slider_button(0), self.widget_hot(w.id, Part::Tool(0)), false, look)?;
            }
            let small = |icon: &super::icons::Icon, x: f32, k: f32| super::gfx::scaled(dc, x, cy, k, k, || self.icon(dc, icon, x, cy, quiet));
            small(ends.0, EDGE + 8.0, if i == 0 { 0.85 } else { 0.68 })?;
            small(ends.1, plan.rc.w - EDGE - 8.0, 0.92)?;
            if state.percent(slider).is_some() {
                self.paint_slider(dc, w, plan, slider, look)?;
            } else {
                self.text(dc, self.widget_label(if state.got_audio { "wNoAudio" } else { "wLoading" }), super::gfx::Face::Text, 12.0, 400, at.x, cy + 4.0, 0.0, at.w, look.fg2)?;
            }
        }
        Ok(())
    }

    pub(super) fn paint_controls(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let plan = self.control_plan(w.id, rc);
        let (small, open) = (Plan::small(rc), plan.row <= 0.0);
        let e = crate::app::ease_out(self.anim_t(w.id, "outputs"));
        self.coming_in(dc, Rect::new(0.0, 0.0, rc.w, rc.h), e, if open { -SLIDE } else { SLIDE }, 0.0, || {
            if open {
                self.win_button(dc, back_rect(), &icons::ARROW_LEFT, self.widget_hot(w.id, Part::Tool(2)), false, look)?;
                self.win_text(dc, self.widget_label("wOutput"), win::Type::Caption, TEXT, HEADER / 2.0, 0.0, rc.w - EDGE - TEXT, look.fg)?;
            } else if plan.glass {
                self.paint_glass_sliders(dc, w, &plan, look)?;
            } else {
                let mode = mode_rect(rc);
                let dark = !self.light;
                // (Only the moon, full and in the accent color while dark mode is on: a filled button here
                // clashes with the widget's corner when that is very round.)
                self.win_button(dc, mode, if dark { &icons::MOON_ON } else { &icons::MOON }, self.widget_hot(w.id, Part::Tool(1)), false, &Look { fg: if dark { look.accent } else { look.fg }, ..look.clone() })?;
                self.win_header(dc, &icons::OPTIONS, self.widget_label(if small { "wControlsShort" } else { "wControls" }), mode.x, look)?;
                self.paint_volume(dc, w, &plan, look)?;
                if self.wid.controls.brightness.is_some() {
                    self.icon_from(dc, &icons::BRIGHTNESS, EDGE, plan.slider_row(1).y + plan.row / 2.0, look.fg)?;
                    self.paint_slider(dc, w, &plan, Slider::Brightness, look)?;
                }
            }
            self.paint_items(dc, w, &plan, look)
        })
    }

    fn paint_volume(&self, dc: &Dc, w: &Widget, plan: &Plan, look: &Look) -> r::R<()> {
        let state = &self.wid.controls;
        let Some(audio) = state.volume else {
            let cy = plan.slider_row(0).y + plan.row / 2.0;
            self.icon_from(dc, &icons::SPEAKER_MUTE, EDGE, cy, look.fg2)?;
            let text = self.widget_label(if state.got_audio { "wNoAudio" } else { "wLoading" });
            let width = plan.rc.w - EDGE - TEXT;
            if self.win_width(text, win::Type::Body) > width {
                return self.win_lines(dc, text, TEXT, cy, width, 2, look.fg2);
            }
            return self.win_text(dc, text, win::Type::Body, TEXT, cy, 0.0, width, look.fg2).map(|_| ());
        };
        // (More sound, more waves, as the one on the taskbar.)
        let icon = match state.percent(Slider::Volume).unwrap_or(audio.percent) {
            _ if audio.mute => &icons::SPEAKER_MUTE,
            0 => &icons::SPEAKER_0,
            1..=50 => &icons::SPEAKER_1,
            _ => &icons::SPEAKER_2,
        };
        self.win_button(dc, plan.slider_button(0), icon, self.widget_hot(w.id, Part::Tool(0)), false, look)?;
        self.paint_slider(dc, w, plan, Slider::Volume, look)
    }

    fn paint_slider(&self, dc: &Dc, w: &Widget, plan: &Plan, slider: Slider, look: &Look) -> r::R<()> {
        let state = &self.wid.controls;
        let Some(pct) = state.percent(slider) else { return Ok(()) };
        let at = plan.slider(slider as usize);
        let down = self.wid.press.as_ref().is_some_and(|p| p.id == w.id && p.part == Some(Part::Slider(slider)));
        let e = if state.held == Some((w.id, slider)) { crate::app::ease_out(self.anim_t(w.id, "thumb")) } else { 1.0 };
        self.win_slider(dc, at, f32::from(pct) / 100.0, self.widget_hot(w.id, Part::Slider(slider)), if down { e } else { 1.0 - e }, look)?;
        if !Plan::small(plan.rc) && !plan.glass {
            self.win_text(dc, &format!("{pct}%"), win::Type::Caption, plan.rc.w - EDGE, at.y + at.h / 2.0, 1.0, 40.0, look.fg2)?;
        }
        Ok(())
    }

    fn paint_items(&self, dc: &Dc, w: &Widget, plan: &Plan, look: &Look) -> r::R<()> {
        let (view, off) = (to_edge(plan.view(), plan.rc.h), self.control_off(w.id, plan));
        super::gfx::cut_off(dc, view, || {
            for (i, (item, _)) in plan.items.iter().enumerate() {
                let row = plan.item(i).offset(0.0, -off);
                if in_view(row, view).is_some() {
                    self.paint_control_item(dc, w, plan, *item, row, look)?;
                }
            }
            Ok(())
        })?;
        match self.controls_track(w, plan.rc) {
            Some(t) => self.paint_scroll(dc, &t, self.bar_grown(Bar::Widget(w.id)), look.fg, 1.0, 0.0),
            None => Ok(()),
        }
    }

    fn paint_control_item(&self, dc: &Dc, w: &Widget, plan: &Plan, item: Item, row: Rect, look: &Look) -> r::R<()> {
        let state = &self.wid.controls;
        let (cy, right) = (row.y + row.h / 2.0, plan.rc.w - EDGE);
        let body = |s: &str, to: f32| self.win_text(dc, s, win::Type::Body, TEXT, cy, 0.0, to - TEXT, look.fg);
        match item {
            // (Nearer to what it names.)
            Item::Label(key) => self.win_text(dc, self.widget_label(key), win::Type::Caption, EDGE, row.bottom() - 12.0, 0.0, right - EDGE, look.fg2).map(|_| ()),
            Item::Message(key) => {
                let key = if key == "wEjectFailed" && Plan::small(plan.rc) { "wEjectFailedShort" } else { key };
                self.icon_from(dc, &icons::WARNING, EDGE, cy, look.fg)?;
                self.win_lines(dc, self.widget_label(key), TEXT, cy, right - TEXT, 2, look.fg)
            }
            Item::Now(i) => {
                let Some(o) = state.outputs.list.get(i) else { return Ok(()) };
                let more = state.outputs.choice().is_some();
                if more {
                    self.win_row(dc, inner_row(row), self.widget_hot(w.id, Part::Tool(2)), false, look)?;
                    self.icon(dc, &icons::CHEVRON_RIGHT, right - 6.0, cy, look.fg2)?;
                }
                self.icon_from(dc, output_icon(o), EDGE, cy, look.fg)?;
                let end = if more { right - 16.0 } else { right };
                // What it is, where its name leaves room for that.
                let said = self.widget_label("wOutput");
                let wide = self.win_width(said, win::Type::Caption);
                let name = state.outputs.short(i);
                let both = self.win_width(name, win::Type::Body) + 12.0 + wide <= end - TEXT;
                if both {
                    self.win_text(dc, said, win::Type::Caption, end, cy, 1.0, wide + 1.0, look.fg2)?;
                }
                body(name, end).map(|_| ())
            }
            Item::Output(i) => {
                let Some(o) = state.outputs.list.get(i) else { return Ok(()) };
                self.win_row(dc, inner_row(row), self.widget_hot(w.id, Part::Output(o.key())), state.outputs.now == Some(i), look)?;
                self.icon_from(dc, output_icon(o), EDGE, cy, look.fg)?;
                self.win_text(dc, state.outputs.short(i), win::Type::Body, TEXT, cy, 0.0, right - TEXT, look.fg).map(|_| ())
            }
            Item::Drive(i) => {
                let Some(d) = state.drives.get(i) else { return Ok(()) };
                self.icon_from(dc, &icons::USB_STICK, EDGE, cy, look.fg)?;
                // (Windows' own way to write it. Its name says enough where there is little room.)
                let name = if Plan::small(plan.rc) && !d.label.is_empty() { d.label.clone() } else if d.label.is_empty() { format!("{}:", d.letter) } else { format!("{} ({}:)", d.label, d.letter) };
                let eject = eject_rect(row);
                body(&name, eject.x)?;
                self.win_button(dc, eject, &icons::EJECT, self.widget_hot(w.id, Part::Drive(d.id())), false, look)
            }
        }
    }
}

/// What is filled of a row pointed at: WinUI's lists leave 2 above and below.
fn inner_row(row: Rect) -> Rect {
    if row.h < ROW.0 + 4.0 { row } else { Rect::new(row.x, row.y + 2.0, row.w, row.h - 4.0) }
}

fn output_icon(o: &sound::Output) -> &'static icons::Icon {
    if o.worn { &icons::HEADPHONES } else { &icons::SPEAKER_BOX }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(id: &str) -> sound::Output {
        sound::Output { id: id.into(), name: id.into(), worn: false }
    }

    #[test]
    fn the_outputs_close_when_there_is_no_other_to_choose() {
        let heard = |list: Vec<sound::Output>| Snapshot::Audio { value: None, outputs: sound::Outputs { list, now: Some(0) }, seq: 0, failed: false };
        let mut state = State { open: Some(7), ..Default::default() };
        state.got(0, heard(vec![output("a"), output("b")]));
        assert_eq!(state.open, Some(7));
        state.got(0, heard(vec![output("a")]));
        assert_eq!(state.open, None);
    }

    #[test]
    fn outputs_have_short_names_that_tell_them_apart() {
        let of = |list: &[(&str, bool)]| {
            let o = sound::Outputs { list: list.iter().map(|(n, worn)| sound::Output { worn: *worn, ..output(n) }).collect(), now: None };
            (0..list.len()).map(|i| o.short(i).to_string()).collect::<Vec<_>>()
        };
        assert_eq!(of(&[("Headphones (Ola's Buds (2))", true), ("Speakers (Realtek(R) Audio)", false), ("Monitor", false), ("(x)", true)]), ["Ola's Buds (2)", "Speakers", "Monitor", "(x)"]);
        assert_eq!(of(&[("Speakers (A)", false), ("Speakers (B)", false)]), ["Speakers (A)", "Speakers (B)"]);
    }

    /// The inside of a widget of this size with corners this round.
    fn inside(size: &str, radius: &str) -> Rect {
        let mut widget = Widget { kind: "controls".into(), size: size.into(), ..Default::default() };
        widget.opts.insert("radius".into(), radius.into());
        let (w, h) = super::super::inner_dims(&widget);
        Rect::new(0.0, 0.0, w, h)
    }

    #[test]
    fn everything_has_its_place_at_every_size() {
        use Item::*;
        for size in ["s", "m", "l"] {
            for radius in ["0", "8", "16", "40"] {
                let rc = inside(size, radius);
                for sliders in [1, 2] {
                    for what in [vec![], vec![Now(0)], vec![Drive(0), Now(0)], vec![Drive(0), Drive(1), Now(0)], vec![Label("wOutput"), Output(0), Output(1), Label("wDrives"), Drive(0)]] {
                        let plan = Plan::new(rc, sliders, false, what.clone());
                        let said = format!("{size} {radius} {sliders} {what:?}: {plan:?}");
                        // Under each other, in the widget, the sliders clear of what is around them.
                        assert!(plan.slider_row(0).y >= HEADER && plan.row >= if radius == "40" { 29.0 } else { ROW.0 }, "{said}");
                        for i in 0..sliders {
                            let (b, s) = (plan.slider_button(i), plan.slider(i));
                            assert!(b.right() < s.x && s.w >= 90.0 && s.right() <= rc.w - EDGE, "{said}");
                            assert!(s.bottom() <= plan.slider_row(i + 1).y + 0.01, "{said}");
                        }
                        let view = plan.view();
                        // Room for a whole row under them, and all of it can be scrolled to.
                        assert!(what.is_empty() || view.h >= plan.items[0].1 - 0.01, "{said}");
                        if let Some(last) = plan.items.len().checked_sub(1) {
                            assert!(plan.item(last).bottom() - plan.stops().pop().unwrap() <= view.bottom() + 1.0, "{said}");
                        }
                        // A drive's button ends where the header's does.
                        assert_eq!(eject_rect(Rect::new(4.0, 0.0, rc.w - 8.0, 32.0)).right(), mode_rect(rc).right());
                    }
                    // The outputs in the sliders' place: two in sight at least.
                    let open = Plan::new(rc, sliders, true, vec![Output(0), Output(1), Output(2)]);
                    assert!(open.view().y == HEADER && open.item(1).bottom() <= open.view().bottom(), "{size} {radius}");
                }
                assert!(back_rect().right() <= TEXT && mode_rect(rc).x > TEXT + 30.0);
            }
        }
    }

    #[test]
    fn what_there_is_shares_the_room() {
        let medium = inside("m", "8");
        // Volume, brightness and the output fill it; a drive more, and the last is scrolled to.
        let three = Plan::new(medium, 2, false, vec![Item::Now(0)]);
        assert!(three.row >= 32.0 && (three.item(0).bottom() - (medium.h - EDGE)).abs() < 3.1, "{} {}", three.row, three.item(0).bottom());
        let four = Plan::new(medium, 2, false, vec![Item::Drive(0), Item::Now(0)]);
        // (Not all four: the last is scrolled to.)
        assert!(four.row >= 29.0 && four.stops().len() > 1, "{} {:?}", four.row, four.stops());
        // The smallest widget has three.
        let small = inside("s", "8");
        let plan = Plan::new(small, 2, false, vec![Item::Now(0)]);
        assert!(plan.row >= 32.0 && plan.item(0).bottom() <= small.h - EDGE && plan.item(0).bottom() > small.h - EDGE - 3.1);
    }
}

#[cfg(all(debug_assertions, feature = "settings-art"))]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/art/samples/controls.rs"));
