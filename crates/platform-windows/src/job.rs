use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::Child;
use std::sync::OnceLock;

use windows::core::PCWSTR;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

pub(crate) fn end_with_app(child: &Child) {
    static JOB: OnceLock<Option<OwnedHandle>> = OnceLock::new();
    let Some(job) = JOB.get_or_init(create) else {
        return;
    };
    // SAFETY: both handles are open for the duration of the call.
    let assigned = unsafe {
        AssignProcessToJobObject(HANDLE(job.as_raw_handle()), HANDLE(child.as_raw_handle()))
    };
    if let Err(error) = assigned {
        tracing::warn!(%error, "FFmpeg could not be tied to the app's lifetime");
    }
}

fn create() -> Option<OwnedHandle> {
    // SAFETY: no security attributes or name are passed, so no pointers are read.
    let handle = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.ok()?;
    // SAFETY: the handle was just created and nothing else owns it.
    let job = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let size = u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()).ok()?;
    // SAFETY: the pointer and size describe `limits`, which lives across the call.
    unsafe {
        SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            size,
        )
    }
    .ok()?;
    Some(job)
}
