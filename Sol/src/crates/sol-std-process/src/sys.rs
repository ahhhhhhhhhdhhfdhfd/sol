/**
    Returns the id of the process that spawned this one, when the
    platform exposes it.

    Available on Windows (toolhelp snapshot) and unix (`getppid`),
    `nil` on other targets or when the lookup fails.
*/
pub fn parent_pid() -> Option<u32> {
    platform::parent_pid()
}

#[cfg(windows)]
mod platform {
    use std::{ffi::c_void, mem::size_of};

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const MAX_PATH: usize = 260;
    const INVALID_HANDLE_VALUE: isize = -1;

    #[repr(C)]
    #[allow(dead_code)] // Full C layout, only some fields are read
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; MAX_PATH],
    }

    unsafe extern "system" {
        #[link_name = "CreateToolhelp32Snapshot"]
        fn create_toolhelp32_snapshot(flags: u32, process_id: u32) -> *mut c_void;
        #[link_name = "Process32FirstW"]
        fn process32_first(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        #[link_name = "Process32NextW"]
        fn process32_next(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        #[link_name = "CloseHandle"]
        fn close_handle(handle: *mut c_void) -> i32;
    }

    pub fn parent_pid() -> Option<u32> {
        let pid = std::process::id();

        // SAFETY: the snapshot call takes plain integers and returns an
        // opaque handle, checked for the documented failure values below.
        let snapshot = unsafe { create_toolhelp32_snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot.is_null() || snapshot as isize == INVALID_HANDLE_VALUE {
            return None;
        }

        // SAFETY: PROCESSENTRY32W is a plain C struct of integers and a
        // fixed array; all-zero is a valid value and dwSize is set below.
        let mut entry: ProcessEntry32W = unsafe { std::mem::zeroed() };
        entry.dw_size = size_of::<ProcessEntry32W>() as u32;

        let mut parent = None;
        // SAFETY: snapshot is a live handle and entry is a valid,
        // correctly sized PROCESSENTRY32W for every call.
        if unsafe { process32_first(snapshot, &mut entry) } != 0 {
            loop {
                if entry.th32_process_id == pid {
                    if entry.th32_parent_process_id != 0 {
                        parent = Some(entry.th32_parent_process_id);
                    }
                    break;
                }
                if unsafe { process32_next(snapshot, &mut entry) } == 0 {
                    break;
                }
            }
        }

        // SAFETY: snapshot is the live handle from above, closed once.
        unsafe { close_handle(snapshot) };

        parent
    }
}

#[cfg(unix)]
mod platform {
    unsafe extern "C" {
        fn getppid() -> i32;
    }

    pub fn parent_pid() -> Option<u32> {
        // SAFETY: getppid takes no arguments and cannot fail.
        let ppid = unsafe { getppid() };
        u32::try_from(ppid).ok().filter(|&pid| pid != 0)
    }
}

#[cfg(not(any(windows, unix)))]
mod platform {
    pub fn parent_pid() -> Option<u32> {
        None
    }
}
