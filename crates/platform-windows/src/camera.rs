use std::ptr;

use windows::core::PWSTR;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, MFCreateAttributes, MFEnumDeviceSources, MFShutdown, MFStartup,
    MFSTARTUP_LITE, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID, MF_VERSION,
};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
};

pub fn cameras() -> Vec<String> {
    std::thread::spawn(|| {
        // SAFETY: COM and Media Foundation are started and stopped on this short-lived thread.
        unsafe {
            let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let names = if MFStartup(MF_VERSION, MFSTARTUP_LITE).is_ok() {
                let names = enumerate().unwrap_or_else(|error| {
                    tracing::warn!(%error, "could not enumerate cameras");
                    Vec::new()
                });
                let _ = MFShutdown();
                names
            } else {
                Vec::new()
            };
            if com {
                CoUninitialize();
            }
            names
        }
    })
    .join()
    .unwrap_or_default()
}

unsafe fn enumerate() -> windows::core::Result<Vec<String>> {
    let mut attributes: Option<IMFAttributes> = None;
    let mut devices: *mut Option<IMFActivate> = ptr::null_mut();
    let mut count = 0;
    // SAFETY: the out-pointers are writable; every returned interface and string is released below.
    unsafe {
        MFCreateAttributes(&mut attributes, 1)?;
        let Some(attributes) = attributes else {
            return Ok(Vec::new());
        };
        attributes.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;
        MFEnumDeviceSources(&attributes, &mut devices, &mut count)?;
        let mut names = Vec::new();
        for index in 0..count as usize {
            let Some(device) = ptr::read(devices.add(index)) else {
                continue;
            };
            let mut text = PWSTR::null();
            let mut length = 0;
            if device
                .GetAllocatedString(
                    &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
                    &mut text,
                    &mut length,
                )
                .is_ok()
            {
                if let Ok(name) = text.to_string() {
                    names.push(name);
                }
                CoTaskMemFree(Some(text.0.cast()));
            }
        }
        CoTaskMemFree(Some(devices.cast()));
        Ok(names)
    }
}
