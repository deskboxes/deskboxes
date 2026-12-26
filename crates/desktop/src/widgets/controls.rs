//! Quick controls: volume, the sound output, brightness, Windows' light or dark mode and USB
//! drives. Core Audio and the slower monitor and storage APIs have separate workers.

pub(super) mod sound;

use super::{
    data::{post_widget, Got},
    gfx::{alpha, mix, Face},
    motion::{in_view, list_ends, list_stops},
    Look, Part,
};
use crate::app::{ease_out, App};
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
    /// The widget that shows the outputs to choose from, in place of what is under the volume.
    open: Option<u32>,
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

// Local coordinates, also used to hit-test and to drag the thumb.
fn slider_track(rc: Rect, slider: Slider) -> Rect {
    let second = slider == Slider::Brightness;
    if rc.w < 200.0 {
        return Rect::new(38.0, if second { 75.0 } else { 46.0 }, rc.w - 92.0, 5.0);
    }
    let step = ((rc.h - 86.0) / 2.0).clamp(43.0, 68.0);
    Rect::new(16.0, 65.0 + if second { step } else { 0.0 }, rc.w - 32.0, 6.0)
}

fn mute_rect(rc: Rect) -> Rect {
    let width = if rc.w < 200.0 { 26.0 } else { 96.0 };
    Rect::new(rc.w - 12.0 - width, 8.0, width, 26.0)
}

/// Windows' light or dark mode: beside Mute, or in its place when there is no `sound`.
fn mode_rect(rc: Rect, sound: bool) -> Rect {
    let mute = mute_rect(rc);
    let right = if sound { mute.x - 6.0 } else { mute.right() };
    Rect::new(right - 26.0, mute.y, 26.0, 26.0)
}

/// Small: the speaker before the volume, that shows the outputs to choose from.
fn speaker_rect(rc: Rect) -> Rect {
    let at = slider_track(rc, Slider::Volume);
    Rect::new(8.0, at.y + at.h / 2.0 - 11.0, 22.0, 22.0)
}

/// Medium and large: the output in use after "Volume" (`label` wide), as wide as its `name` takes.
fn name_rect(rc: Rect, label: f32, name: f32) -> Rect {
    let x = 38.0 + label + 5.0;
    Rect::new(x, slider_track(rc, Slider::Volume).y - 24.0, (name + 32.0).min(rc.w - 56.0 - x), 19.0)
}

/// Where the outputs to choose from begin.
fn outputs_top(rc: Rect) -> f32 {
    slider_track(rc, Slider::Volume).bottom() + if rc.w < 200.0 { 12.0 } else { 14.0 }
}

/// How long the outputs take to show (and to give way again).
const OPEN_S: f32 = 0.2;

/// A row of the drives, and of the outputs.
const DRIVE: f32 = 28.0;

fn drive_rect(rc: Rect, brightness: bool, index: usize) -> Rect {
    let last = if brightness { Slider::Brightness } else { Slider::Volume };
    let track = slider_track(rc, last);
    let y = if rc.w < 200.0 { track.y + 16.0 } else { track.y + 21.0 };
    Rect::new(12.0, y + index as f32 * DRIVE, rc.w - 24.0, 24.0)
}

/// The output `i`'s row, the first one's top at `y`.
fn output_row(rc: Rect, y: f32, i: usize) -> Rect {
    Rect::new(8.0, y + i as f32 * DRIVE, rc.w - 16.0, DRIVE)
}

fn eject_rect(row: Rect) -> Rect {
    Rect::new(row.right() - 59.0, row.y, 59.0, row.h)
}

impl App {
    /// What scrolls (the drives, or the outputs to choose from): where it shows, how far it is
    /// scrolled as drawn now, and how far it scrolls.
    fn control_list(&self, id: u32, rc: Rect) -> (Rect, f32, f32) {
        let (view, stops) = self.control_stops(id, rc);
        let max = stops.last().copied().unwrap_or(0.0);
        (view, self.scrolled(id, max), max)
    }

    /// Where it shows, and where it comes to rest.
    fn control_stops(&self, id: u32, rc: Rect) -> (Rect, Vec<f32>) {
        let state = &self.wid.controls;
        let (y, rows) = if state.open == Some(id) {
            (outputs_top(rc), state.outputs.list.len())
        } else {
            (drive_rect(rc, state.brightness.is_some(), 0).y, state.drives.len())
        };
        let reserved = if state.hardware_message.is_some() || state.audio_failed { 34.0 } else { 5.0 };
        let room = (rc.h - y - reserved).max(DRIVE);
        (Rect::new(0.0, y, rc.w, room), list_stops(std::iter::repeat_n(DRIVE, rows), room))
    }

    /// What shows the outputs to choose from, when there is more than one.
    fn output_rect(&self, rc: Rect) -> Option<Rect> {
        let output = self.wid.controls.outputs.choice()?;
        Some(if rc.w < 200.0 {
            speaker_rect(rc)
        } else {
            name_rect(rc, self.text_width(self.widget_label("wVolume"), Face::Text, 13.0, 500), self.text_width(&output.name, Face::Text, 12.0, 400))
        })
    }

    /// The outputs to choose from shown in widget `w`, or what they took the place of.
    fn outputs_show(&mut self, w: &Widget, show: bool) {
        self.wid.controls.open = show.then_some(w.id);
        let (width, height) = super::inner_dims(w);
        let (view, _, max) = self.control_list(w.id, Rect::new(0.0, 0.0, width, height));
        // (The one in use is in sight.)
        let at = self.wid.controls.outputs.now.filter(|_| show).map_or(0.0, |i| (i + 1) as f32 * DRIVE - view.h);
        self.wid.scroll.entry(w.id).or_default().go(at.clamp(0.0, max), 0.0);
        if self.moves(w) {
            self.anim_start(w.id, "outputs", OPEN_S);
        }
        self.widget_redraw();
    }

    /// The wheel over the drives or the outputs, one a notch.
    pub(super) fn controls_wheel(&mut self, w: &Widget, notches: f32) -> bool {
        let (width, height) = super::inner_dims(w);
        let (_, stops) = self.control_stops(w.id, Rect::new(0.0, 0.0, width, height));
        self.wheel_rows(w.id, notches, &stops, DRIVE)
    }

    pub(super) fn controls_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        let mut parts = Vec::new();
        let state = &self.wid.controls;
        let open = state.open == Some(w.id);
        if state.volume.is_some() {
            parts.push((mute_rect(rc), Part::Tool(0)));
        }
        parts.push((mode_rect(rc, state.volume.is_some()), Part::Tool(1)));
        if let Some(at) = self.output_rect(rc) {
            parts.push((at, Part::Tool(2)));
        }
        for slider in [Slider::Volume, Slider::Brightness] {
            if state.percent(slider).is_some() && !(open && slider == Slider::Brightness) {
                let at = slider_track(rc, slider);
                parts.push((Rect::new(at.x, at.y - 7.0, at.w, at.h + 14.0), Part::Slider(slider)));
            }
        }
        let bright = state.brightness.is_some();
        let (view, off, _) = self.control_list(w.id, rc);
        if open {
            for (i, output) in state.outputs.list.iter().enumerate() {
                if let Some(at) = in_view(output_row(rc, view.y - off, i), view) {
                    parts.push((at, Part::Output(output.key())));
                }
            }
            return parts;
        }
        for (i, drive) in state.drives.iter().enumerate() {
            if let Some(at) = in_view(eject_rect(drive_rect(rc, bright, i).offset(0.0, -off)), view) {
                parts.push((at, Part::Drive(drive.id())));
            }
        }
        parts
    }

    pub(super) fn control_slide(&mut self, slider: Slider, widget: Rect, x: f32) {
        let at = slider_track(widget, slider);
        let value = (((x - widget.x - at.x) / at.w).clamp(0.0, 1.0) * 100.0).round() as u8;
        if self.wid.controls.set(slider, value) {
            self.widget_redraw();
        }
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
                self.outputs_show(w, false);
            }
            Part::Drive(id) => {
                if let Some(drive) = self.wid.controls.drives.iter().find(|d| d.id() == id) {
                    let _ = worker.hardware.send(HardwareCommand::Eject(drive.clone()));
                }
            }
            _ => {}
        }
    }

    pub(super) fn paint_controls(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let state = &self.wid.controls;
        let small = rc.w < 200.0;
        let mute = mute_rect(rc);
        let mode = mode_rect(rc, state.volume.is_some());
        self.widget_heading(dc, if small { "wControlsShort" } else { "wControls" }, "\u{E9E9}", mode.x - 6.0, look)?;
        self.widget_button_face(dc, mode, self.widget_hot(w.id, Part::Tool(1)), look)?;
        // (Lit while dark mode is on.)
        if !self.light {
            r::fill_round(dc, super::rf(mode), 6.0, alpha(look.accent, 0.3))?;
        }
        self.glyph(dc, "\u{E708}", 14.0, mode.x + 13.0, mode.y + 13.0, look.fg)?;
        if let Some(audio) = state.volume {
            let hot = self.widget_hot(w.id, Part::Tool(0));
            if small {
                self.widget_button_face(dc, mute, hot, look)?;
                self.glyph(dc, if audio.mute { "\u{E74F}" } else { "\u{E767}" }, 14.0, mute.x + 13.0, mute.y + 13.0, look.fg)?;
            } else {
                self.widget_button(dc, self.widget_label(if audio.mute { "wUnmute" } else { "wMute" }), mute, hot, look)?;
            }
            self.paint_slider(dc, w, rc, Slider::Volume, look)?;
        } else {
            let key = if state.got_audio { "wNoAudio" } else { "wLoading" };
            self.widget_copy_lines(dc, key, Rect::new(12.0, 39.0, rc.w - 24.0, 26.0), look)?;
        }
        let top = outputs_top(rc) - 6.0;
        let e = ease_out(self.anim_t(w.id, "outputs"));
        self.coming_in(dc, Rect::new(0.0, top, rc.w, rc.h - top), e, 0.0, -6.0, || {
            if state.open == Some(w.id) {
                self.paint_outputs(dc, w, rc, look)
            } else {
                self.paint_slider(dc, w, rc, Slider::Brightness, look)?;
                self.paint_drives(dc, w, rc, look)
            }
        })?;
        let (view, off, max) = self.control_list(w.id, rc);
        if max > 0.0 {
            let y = view.y + off / max * (view.h - DRIVE);
            r::fill_round(dc, r::rect(rc.w - 7.0, y + 3.0, 2.0, 18.0), 1.0, look.fg3)?;
        }
        if let Some(key) = state.message() {
            let y = (rc.h - 32.0).max(if state.open != Some(w.id) && state.drives.is_empty() { view.y } else { view.y + 24.0 });
            self.widget_copy_lines(dc, key, Rect::new(12.0, y, rc.w - 24.0, rc.h - y), look)?;
        }
        Ok(())
    }

    fn paint_slider(&self, dc: &Dc, w: &Widget, rc: Rect, slider: Slider, look: &Look) -> r::R<()> {
        let (state, small) = (&self.wid.controls, rc.w < 200.0);
        let Some(pct) = state.percent(slider) else { return Ok(()) };
        let at = slider_track(rc, slider);
        let (title, icon) = match slider {
            Slider::Volume => ("wVolume", if state.volume.is_some_and(|a| a.mute) { "\u{E74F}" } else { "\u{E767}" }),
            Slider::Brightness => ("wBrightness", "\u{E706}"),
        };
        let cy = at.y + at.h / 2.0;
        let y = if small { cy } else { at.y - 14.0 };
        let output = self.output_rect(rc).filter(|_| slider == Slider::Volume);
        let (hot, open) = (self.widget_hot(w.id, Part::Tool(2)), state.open == Some(w.id));
        if let Some(b) = output.filter(|_| small) {
            self.widget_button_face(dc, b, hot.max(if open { 0.6 } else { 0.0 }), look)?;
        }
        // (Small: a loudspeaker, not Mute's sound waves again.)
        let (icon, size, ink) = if small && output.is_some() { ("\u{E7F5}", 13.0, look.fg) } else { (icon, 14.0, look.fg2) };
        self.glyph(dc, icon, size, if small { 19.0 } else { 23.0 }, y, ink)?;
        if !small {
            self.text(dc, self.widget_label(title), Face::Text, 13.0, 500, 38.0, y + 4.5, 0.0, rc.w - 98.0, look.fg)?;
        }
        if let (Some(b), Some(o)) = (output.filter(|_| !small), state.outputs.choice()) {
            r::fill_round(dc, super::rf(b), 5.0, alpha(look.fg, 0.1 * hot.max(if open { 0.6 } else { 0.0 })))?;
            let ink = mix(look.fg2, look.fg, hot);
            self.text(dc, &o.name, Face::Text, 12.0, 400, b.x + 7.0, y + 4.0, 0.0, b.w - 28.0, ink)?;
            self.glyph(dc, if open { "\u{E70E}" } else { "\u{E70D}" }, 9.0, b.right() - 11.0, y + 0.5, ink)?;
        }
        self.text(dc, &format!("{pct}%"), Face::Display, if small { 12.0 } else { 14.0 }, 600, rc.w - 12.0, y + 4.5, 1.0, 38.0, look.fg)?;
        let pos = f32::from(pct) / 100.0;
        super::widget_bar(dc, at, pos, look.accent, look)?;
        let x = at.x + at.w * pos;
        let radius = 6.5 + 1.5 * self.widget_hot(w.id, Part::Slider(slider));
        dc.fill(r::Shape::Circle(x, cy, radius + 1.0), look.line)?;
        dc.fill(r::Shape::Circle(x, cy, radius), r::rgba(255, 255, 255, 1.0))?;
        dc.fill(r::Shape::Circle(x, cy, radius - 2.5), look.accent)
    }

    fn paint_outputs(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let outputs = &self.wid.controls.outputs;
        let (view, off, _) = self.control_list(w.id, rc);
        let left = if rc.w < 200.0 { 22.0 } else { 28.0 };
        let ends = list_ends((0..outputs.list.len()).map(|i| output_row(rc, view.y - off, i)), view);
        super::gfx::faded_by(dc, ends.view, ends.top, ends.bottom, || outputs.list.iter().enumerate().try_for_each(|(i, output)| -> r::R<()> {
            let row = output_row(rc, view.y - off, i);
            if in_view(row, view).is_none() {
                return Ok(());
            }
            let (hot, now) = (self.widget_hot(w.id, Part::Output(output.key())), outputs.now == Some(i));
            if hot > 0.0 || now {
                let base = if now { alpha(look.accent, 0.1) } else { alpha(look.line, 0.0) };
                r::fill_round(dc, super::rf(Rect::new(row.x, row.y + 1.0, row.w, row.h - 2.0)), 6.0, mix(base, look.line, hot))?;
            }
            let mid = row.y + row.h / 2.0;
            if now {
                self.glyph(dc, "\u{E73E}", 11.0, row.x + left / 2.0, mid, look.accent)?;
            }
            self.text(dc, &output.name, Face::Text, 12.5, if now { 600 } else { 400 }, row.x + left, mid + 4.5, 0.0, row.w - left - 6.0, look.fg).map(|_| ())
        }))
    }

    fn paint_drives(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let (state, small) = (&self.wid.controls, rc.w < 200.0);
        let bright = state.brightness.is_some();
        let first = drive_rect(rc, bright, 0);
        if !small {
            r::fill_rect(dc, r::rect(16.0, first.y - 4.0, rc.w - 32.0, 1.0), look.line)?;
        }
        if state.drives.is_empty() && state.got_hardware && state.message().is_none() {
            if small {
                self.widget_copy_lines(dc, "wNoDrives", Rect::new(first.x, first.y + 4.0, first.w, 30.0), look)?;
            } else {
                // (Where the first drive would be.)
                let cy = first.y + first.h / 2.0;
                self.glyph(dc, "\u{E88E}", 16.0, 24.0, cy, look.fg2)?;
                self.text(dc, self.widget_label("wNoDrives"), Face::Text, 12.5, 400, 40.0, cy + 4.0, 0.0, rc.w - 56.0, look.fg2)?;
            }
        }
        let (view, off, _) = self.control_list(w.id, rc);
        let ends = list_ends((0..state.drives.len()).map(|i| drive_rect(rc, bright, i).offset(0.0, -off)), view);
        super::gfx::faded_by(dc, ends.view, ends.top, ends.bottom, || state.drives.iter().enumerate().try_for_each(|(i, drive)| -> r::R<()> {
            let row = drive_rect(rc, bright, i).offset(0.0, -off);
            if in_view(row, view).is_none() {
                return Ok(());
            }
            self.text(dc, &format!("{}:  {}", drive.letter, drive.label), Face::Text, 12.0, 500, row.x, row.y + 16.0, 0.0, row.w - 65.0, look.fg)?;
            self.widget_button(dc, self.widget_label("wEject"), eject_rect(row), self.widget_hot(w.id, Part::Drive(drive.id())), look)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outputs_close_when_there_is_no_other_to_choose() {
        let output = |id: &str| sound::Output { id: id.into(), name: id.into() };
        let heard = |list: Vec<sound::Output>| Snapshot::Audio { value: None, outputs: sound::Outputs { list, now: Some(0) }, seq: 0, failed: false };
        let mut state = State { open: Some(7), ..Default::default() };
        state.got(0, heard(vec![output("a"), output("b")]));
        assert_eq!(state.open, Some(7));
        state.got(0, heard(vec![output("a")]));
        assert_eq!(state.open, None);
    }

    #[test]
    fn controls_hit_targets_stay_separate_at_every_size() {
        for size in ["s", "m", "l"] {
            for radius in ["0", "16", "40"] {
                let mut widget = Widget { kind: "controls".into(), size: size.into(), ..Default::default() };
                widget.opts.insert("radius".into(), radius.into());
                let (w, h) = super::super::inner_dims(&widget);
                let rc = Rect::new(0.0, 0.0, w, h);
                let volume = slider_track(rc, Slider::Volume);
                let brightness = slider_track(rc, Slider::Brightness);
                assert!(volume.w > 0.0 && volume.right() < w);
                assert!(mute_rect(rc).bottom() <= volume.y - 7.0);
                // Light or dark: left of Mute, clear of it, in its corner without sound.
                let (mute, mode) = (mute_rect(rc), mode_rect(rc, true));
                assert!(mode.right() + 4.0 <= mute.x && mode.x > w * 0.4, "{size} {radius}");
                assert_eq!(mode_rect(rc, false).right(), mute.right());
                // The output in use: between the header and the volume's thumb, clear of the percentage.
                if size == "s" {
                    let speaker = speaker_rect(rc);
                    assert!(speaker.y >= mute.bottom() && speaker.right() <= volume.x - 8.0 && speaker.bottom() <= brightness.y - 7.0);
                } else {
                    for name in [30.0, 900.0] {
                        let at = name_rect(rc, 60.0, name);
                        assert!(at.y >= mute.bottom() && at.bottom() <= volume.y - 5.0 && at.right() <= w - 50.0 && at.w > 60.0);
                    }
                }
                // The outputs to choose from: under the volume, two rows at least.
                let row = output_row(rc, outputs_top(rc), 1);
                assert!(outputs_top(rc) >= volume.bottom() + 8.0 && row.bottom() <= h && row.right() <= w, "{size} {radius}");
                assert!(volume.bottom() + 7.0 <= brightness.y - 7.0);
                for bright in [true, false] {
                    let last = if bright { brightness } else { volume };
                    let eject = eject_rect(drive_rect(rc, bright, 0));
                    assert!(eject.y >= last.bottom() + 7.0 && eject.bottom() <= h);
                }
            }
        }
    }
}

#[cfg(all(debug_assertions, feature = "settings-art"))]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/art/samples/controls.rs"));
