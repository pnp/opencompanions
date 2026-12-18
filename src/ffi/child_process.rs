#![allow(unsafe_code)]

use alloc::{vec, vec::Vec};
use core::{
    ffi::c_void,
    mem::{size_of, size_of_val},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_INVALID_PARAMETER, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
    },
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
        },
        Threading::{
            DeleteProcThreadAttributeList, InitializeProcThreadAttributeList,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST, UpdateProcThreadAttribute,
        },
    },
};

pub(super) struct Attributes<'a> {
    buffer: Vec<usize>,
    _handles: &'a [HANDLE],
}

impl<'a> Attributes<'a> {
    pub(super) fn new(handles: &'a [HANDLE]) -> Result<Self, u32> {
        if handles.is_empty()
            || handles.len() > 64
            || handles
                .iter()
                .any(|handle| handle.is_null() || *handle == INVALID_HANDLE_VALUE)
        {
            return Err(ERROR_INVALID_PARAMETER);
        }
        let mut size = 0;
        // SAFETY: Null queries the size of one process-creation attribute.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &raw mut size) };
        if size == 0 || size > 65_536 {
            return Err(ERROR_INVALID_PARAMETER);
        }
        let mut buffer = vec![0; size.div_ceil(size_of::<usize>())];
        // SAFETY: Pointer-aligned buffer contains at least the requested writable bytes.
        if unsafe {
            InitializeProcThreadAttributeList(buffer.as_mut_ptr().cast(), 1, 0, &raw mut size)
        } == 0
        {
            // SAFETY: Read immediately after the failing API call.
            return Err(unsafe { GetLastError() });
        }
        let mut attributes = Self {
            buffer,
            _handles: handles,
        };
        // SAFETY: The borrowed handle array and aligned list stay live through process creation.
        if unsafe {
            UpdateProcThreadAttribute(
                attributes.pointer().cast(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr().cast(),
                size_of_val(handles),
                ptr::null_mut(),
                ptr::null(),
            )
        } == 0
        {
            // SAFETY: Capture the failure before the initialized list is dropped.
            return Err(unsafe { GetLastError() });
        }
        Ok(attributes)
    }

    pub(super) fn pointer(&mut self) -> *mut c_void {
        self.buffer.as_mut_ptr().cast()
    }
}

impl Drop for Attributes<'_> {
    fn drop(&mut self) {
        // SAFETY: The initialized list still owns its aligned backing allocation.
        unsafe { DeleteProcThreadAttributeList(self.pointer().cast()) };
    }
}

pub(super) struct Job(HANDLE);

impl Job {
    pub(super) fn new() -> Result<Self, u32> {
        // SAFETY: Create an unnamed, non-inherited job owned only by this process.
        let raw = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        if raw.is_null() {
            // SAFETY: Read immediately after the failing API call.
            return Err(unsafe { GetLastError() });
        }
        let job = Self(raw);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
        // SAFETY: Owned job and initialized, correctly sized limit structure.
        if unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                u32::try_from(size_of_val(&limits)).map_err(|_| ERROR_INVALID_PARAMETER)?,
            )
        } == 0
        {
            // SAFETY: Capture the failure before closing the job.
            return Err(unsafe { GetLastError() });
        }
        Ok(job)
    }

    pub(super) fn assign(&self, process: HANDLE) -> Result<(), u32> {
        // SAFETY: Caller holds the process handle and has not resumed its primary thread.
        if unsafe { AssignProcessToJobObject(self.0, process) } == 0 {
            // SAFETY: Read immediately after the failing API call.
            Err(unsafe { GetLastError() })
        } else {
            Ok(())
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: Close only this owned job, terminating any child that has not exited.
        unsafe { CloseHandle(self.0) };
    }
}
