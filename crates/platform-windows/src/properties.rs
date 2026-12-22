use std::path::Path;

use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{PROPERTYKEY, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, IBindCtx, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::PropertiesSystem::{
    IPropertyDescription, IPropertyStore, PSFormatForDisplayAlloc, PSGetPropertyDescription,
    SHGetPropertyStoreFromParsingName, GPS_DEFAULT, PDFF_DEFAULT,
};

const MOST_PROPERTIES: u32 = 200;

struct Com(bool);

impl Com {
    fn start() -> windows::core::Result<Self> {
        // SAFETY: no pointer is passed and the matching CoUninitialize runs in Drop when this call owns the apartment.
        let status = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if status == RPC_E_CHANGED_MODE {
            Ok(Self(false))
        } else {
            status.ok().map(|()| Self(true))
        }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: this runs once for the successful CoInitializeEx in Com::start on the same thread.
            unsafe { CoUninitialize() };
        }
    }
}

pub fn read(path: &Path) -> windows::core::Result<Vec<(String, String)>> {
    let _com = Com::start()?;
    let name = HSTRING::from(path.as_os_str());
    // SAFETY: the path string outlives the call and no bind context is passed.
    let store: IPropertyStore =
        unsafe { SHGetPropertyStoreFromParsingName(&name, None::<&IBindCtx>, GPS_DEFAULT) }?;
    // SAFETY: the property store is live for the duration of the call.
    let count = unsafe { store.GetCount() }?;
    let mut properties = Vec::new();
    for index in 0..count.min(MOST_PROPERTIES) {
        let mut key = PROPERTYKEY::default();
        // SAFETY: `index` is below the count and `key` is a valid out pointer.
        if unsafe { store.GetAt(index, &mut key) }.is_err() {
            continue;
        }
        if let Some(property) = describe(&store, &key) {
            properties.push(property);
        }
    }
    properties.sort();
    Ok(properties)
}

fn describe(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<(String, String)> {
    // SAFETY: the store and key are live for the duration of the call.
    let value = unsafe { store.GetValue(key) }.ok()?;
    let mut raw = std::ptr::null_mut();
    // SAFETY: `key` is live, the interface id matches the requested type and `raw` receives an owned reference.
    unsafe {
        PSGetPropertyDescription(
            key,
            &<IPropertyDescription as windows::core::Interface>::IID,
            &mut raw,
        )
    }
    .ok()?;
    // SAFETY: the call succeeded, so `raw` is an IPropertyDescription reference that is now owned here.
    let description = unsafe { <IPropertyDescription as windows::core::Interface>::from_raw(raw) };
    // SAFETY: the description is live and returns a CoTaskMem string.
    let label = take(unsafe { description.GetDisplayName() }.ok()?)?;
    // SAFETY: the key and value are live for the duration of the call.
    let shown = take(unsafe { PSFormatForDisplayAlloc(key, &value, PDFF_DEFAULT) }.ok()?)?;
    (!label.is_empty() && !shown.is_empty()).then_some((label, shown))
}

fn take(text: PWSTR) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: `text` is a terminated UTF-16 string allocated by the property system.
    let value = unsafe { text.to_string() }.ok();
    // SAFETY: `text` was allocated with the COM allocator and is freed exactly once.
    unsafe { CoTaskMemFree(Some(text.0.cast())) };
    value
}
