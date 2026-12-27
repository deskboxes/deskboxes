//! The sound outputs: which there are, which one Windows plays through, and choosing another.
//! Choosing goes through `IPolicyConfig`, as Windows' own Sound page does: Microsoft does not
//! document it, so on a Windows without it the choice fails, and the widget says so.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use windows::core::{implement, interface, GUID, PCWSTR, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::{PKEY_Device_DeviceDesc, PKEY_Device_FriendlyName};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};

/// An output Windows can play through now.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Output {
    pub id: String,
    pub name: String,
    /// Headphones, or a headset.
    pub worn: bool,
}

impl Output {
    pub fn key(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.id.hash(&mut h);
        h.finish()
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct Outputs {
    pub list: Vec<Output>,
    /// The one Windows plays through, by its place in the list.
    pub now: Option<usize>,
}

impl Outputs {
    /// The output in use, when there is another to choose.
    pub fn choice(&self) -> Option<&Output> {
        self.list.get(self.now?).filter(|_| self.list.len() > 1)
    }

    /// What `list[i]` is called for short: the headphones' own name, what else it is ("Speakers"),
    /// and all Windows says where that would be the same for two of them.
    pub fn short(&self, i: usize) -> &str {
        fn name(o: &Output) -> &str {
            let parts = o.name.strip_suffix(')').and_then(|s| s.split_once(" (")).filter(|(a, b)| !a.is_empty() && !b.is_empty());
            parts.map_or(&o.name, |(what, whose)| if o.worn { whose } else { what })
        }
        let own = name(&self.list[i]);
        if self.list.iter().filter(|o| name(o) == own).count() > 1 { &self.list[i].name } else { own }
    }

    pub fn read(enumerator: &IMMDeviceEnumerator) -> Self {
        let list: Vec<Output> = unsafe {
            let Ok(all) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return Self::default() };
            (0..all.GetCount().unwrap_or(0)).filter_map(|i| all.Item(i).ok()).filter_map(|d| Some(Output { id: id_of(&d)?, name: name_of(&d)?, worn: worn(&d) })).collect()
        };
        let default = default_id(enumerator, eMultimedia);
        let now = default.and_then(|id| list.iter().position(|o| o.id == id));
        Self { list, now }
    }
}

/// What `p` says, and it given back.
unsafe fn taken(p: PWSTR) -> Option<String> {
    let s = p.to_string().ok();
    CoTaskMemFree(Some(p.0 as _));
    s
}

fn id_of(device: &IMMDevice) -> Option<String> {
    unsafe { taken(device.GetId().ok()?) }
}

/// As Windows' sound settings call it: "Speakers (Realtek Audio)".
fn name_of(device: &IMMDevice) -> Option<String> {
    let value = unsafe { device.OpenPropertyStore(STGM_READ).ok()?.GetValue(&PKEY_Device_FriendlyName).ok()? };
    let name = value.to_string();
    (!name.is_empty()).then_some(name)
}

/// Whether it is worn on the head, by what its driver says it is.
fn worn(device: &IMMDevice) -> bool {
    let value = unsafe { device.OpenPropertyStore(STGM_READ).and_then(|s| s.GetValue(&PKEY_AudioEndpoint_FormFactor)) };
    let form = value.ok().and_then(|v| u32::try_from(&v).ok()).map(|v| EndpointFormFactor(v as i32));
    form == Some(Headphones) || form == Some(Headset)
}

fn default_id(enumerator: &IMMDeviceEnumerator, role: ERole) -> Option<String> {
    id_of(&unsafe { enumerator.GetDefaultAudioEndpoint(eRender, role).ok()? })
}

/// What a newly chosen output is used for. Calls go along when they used the same output as the
/// rest; one chosen for them alone (a headset) stays.
fn roles(was: &Option<String>, calls: &Option<String>) -> &'static [ERole] {
    if calls.is_some() && calls == was {
        &[eConsole, eMultimedia, eCommunications]
    } else {
        &[eConsole, eMultimedia]
    }
}

const POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// (Only the one that is called is described; the ones before it keep its place.)
mod policy {
    #![allow(dead_code)]
    use super::{interface, ERole, PCWSTR};
    use windows::core::{IUnknown, IUnknown_Vtbl, HRESULT};

    #[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    pub unsafe trait IPolicyConfig: IUnknown {
        fn mix_format(&self) -> HRESULT;
        fn device_format(&self) -> HRESULT;
        fn reset_device_format(&self) -> HRESULT;
        fn set_device_format(&self) -> HRESULT;
        fn processing_period(&self) -> HRESULT;
        fn set_processing_period(&self) -> HRESULT;
        fn share_mode(&self) -> HRESULT;
        fn set_share_mode(&self) -> HRESULT;
        fn property_value(&self) -> HRESULT;
        fn set_property_value(&self) -> HRESULT;
        pub fn set_default_endpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
    }
}
use policy::IPolicyConfig;

/// Windows plays through the output `id` from now on. False: it would not.
pub(super) fn choose(enumerator: &IMMDeviceEnumerator, id: &str) -> bool {
    let (was, calls) = (default_id(enumerator, eMultimedia), default_id(enumerator, eCommunications));
    let Ok(policy) = (unsafe { CoCreateInstance::<_, IPolicyConfig>(&POLICY_CONFIG, None, CLSCTX_ALL) }) else { return false };
    let id = super::wide(id);
    let failed = roles(&was, &calls).iter().filter(|role| unsafe { policy.set_default_endpoint(PCWSTR(id.as_ptr()), **role) }.is_err()).count();
    failed == 0
}

/// Told when an output comes, goes, is renamed or becomes the one in use: they are listed again
/// only then.
pub(super) struct Watch {
    told: Option<Told>,
    changed: Arc<AtomicBool>,
}

impl Watch {
    pub fn new(enumerator: &IMMDeviceEnumerator) -> Self {
        let changed = Arc::new(AtomicBool::new(true));
        let set = changed.clone();
        Self { told: Told::new(enumerator, move || set.store(true, Ordering::Release)), changed }
    }

    /// Whether to list them again (not told at all: each time).
    pub fn changed(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel) || self.told.is_none()
    }
}

/// Calls `f` when a sound device comes, goes, connects, is renamed or becomes the one in use, until
/// it is dropped. (On a thread of Windows' own, which must not be kept waiting.)
pub(in crate::widgets) struct Told {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
}

impl Told {
    pub fn new(enumerator: &IMMDeviceEnumerator, f: impl Fn() + Send + Sync + 'static) -> Option<Self> {
        let client: IMMNotificationClient = Listener(Box::new(f)).into();
        unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }.ok()?;
        Some(Self { enumerator: enumerator.clone(), client })
    }
}

impl Drop for Told {
    fn drop(&mut self) {
        let _ = unsafe { self.enumerator.UnregisterEndpointNotificationCallback(&self.client) };
    }
}

#[implement(IMMNotificationClient)]
struct Listener(Box<dyn Fn() + Send + Sync>);

impl Listener {
    fn tell(&self) -> windows::core::Result<()> {
        (self.0)();
        Ok(())
    }
}

impl IMMNotificationClient_Impl for Listener_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> windows::core::Result<()> {
        self.tell()
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> windows::core::Result<()> {
        self.tell()
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> windows::core::Result<()> {
        self.tell()
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> windows::core::Result<()> {
        self.tell()
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, key: &PROPERTYKEY) -> windows::core::Result<()> {
        if *key == PKEY_Device_FriendlyName || *key == PKEY_Device_DeviceDesc {
            self.tell()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(id: &str) -> Output {
        Output { id: id.into(), name: format!("Speakers ({id})"), worn: false }
    }

    #[test]
    fn calls_follow_the_output_only_when_they_shared_it() {
        let (a, b) = (Some("a".to_string()), Some("b".to_string()));
        assert_eq!(roles(&a, &a), [eConsole, eMultimedia, eCommunications]);
        assert_eq!(roles(&a, &b), [eConsole, eMultimedia]);
        assert_eq!(roles(&a, &None), [eConsole, eMultimedia]);
    }

    #[test]
    fn one_output_is_no_choice() {
        assert!(Outputs::default().choice().is_none());
        assert!(Outputs { list: vec![out("a")], now: Some(0) }.choice().is_none());
        assert!(Outputs { list: vec![out("a"), out("b")], now: None }.choice().is_none());
        assert_eq!(Outputs { list: vec![out("a"), out("b")], now: Some(1) }.choice(), Some(&out("b")));
    }

    /// On this PC, changing nothing: the output in use is chosen again, and one there is not is
    /// refused (so the call is the right one of an interface that is not documented).
    /// `cargo test -p deskboxes sound -- --ignored --nocapture`
    #[test]
    #[ignore = "asks this PC's sound outputs"]
    fn windows_takes_the_choice() {
        let _com = super::super::Com::init();
        let e: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.unwrap();
        let all = Outputs::read(&e);
        println!("{all:#?}");
        let now = &all.list[all.now.expect("an output in use")];
        assert!(choose(&e, &now.id));
        assert!(!choose(&e, "{0.0.0.00000000}.{00000000-0000-0000-0000-000000000000}"));
        assert_eq!(Outputs::read(&e), all);
    }
}
