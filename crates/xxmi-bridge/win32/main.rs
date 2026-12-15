#![no_std]
#![no_main]

mod cmdline;

use core::ffi::c_void;
use core::mem;
use core::panic::PanicInfo;
use core::ptr;
use core::slice;

use cmdline::{ERR_BAD_ARGS, WideBuf, Win32CmdParser, parse_wide_u32, wide_eq_ascii};

type Handle = *mut c_void;

const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
const INVALID_HANDLE_VALUE: Handle = (-1isize) as Handle;
const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;

const ERR_LOAD_LIBRARY: u32 = 10;
const ERR_PROC_ADDR: u32 = 11;
const ERR_INJECT: u32 = 12;
const ERR_TARGET_TIMEOUT: u32 = 13;

type InjectFn = unsafe extern "C" fn(u32, *const u16, i32) -> i32;

#[repr(C)]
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
    sz_exe_file: [u16; 260],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCommandLineW() -> *const u16;
    fn lstrlenW(s: *const u16) -> i32;
    fn GetStdHandle(n_std_handle: u32) -> Handle;
    fn WriteFile(h: Handle, buf: *const u8, len: u32, written: *mut u32, ov: *mut c_void) -> i32;
    fn FlushFileBuffers(h: Handle) -> i32;
    fn LoadLibraryW(lp_lib_file_name: *const u16) -> Handle;
    fn GetProcAddress(h_module: Handle, lp_proc_name: *const u8) -> *const c_void;
    fn FreeLibrary(h_lib_module: Handle) -> i32;
    fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> Handle;
    fn Process32FirstW(h_snapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(h_snapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
    fn CloseHandle(h_object: Handle) -> i32;
    fn Sleep(dw_milliseconds: u32);
    fn ExitProcess(code: u32) -> !;
}

// Keep all large buffers in .bss to avoid __chkstk stack probes under /NODEFAULTLIB.
static mut ARG_LOADER: WideBuf<1024> = WideBuf::new();
static mut ARG_DLL: WideBuf<1024> = WideBuf::new();
static mut ARG_TARGET: WideBuf<512> = WideBuf::new();
static mut ARG_TIMEOUT: WideBuf<64> = WideBuf::new();
static mut SCRATCH: WideBuf<1024> = WideBuf::new();
static mut PROC_ENTRY: ProcessEntry32W = ProcessEntry32W {
    dw_size: 0,
    cnt_usage: 0,
    th32_process_id: 0,
    th32_default_heap_id: 0,
    th32_module_id: 0,
    cnt_threads: 0,
    th32_parent_process_id: 0,
    pc_pri_class_base: 0,
    dw_flags: 0,
    sz_exe_file: [0u16; 260],
};

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    unsafe { ExitProcess(1) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memset(dst: *mut u8, val: i32, count: usize) -> *mut u8 {
    let mut i = 0;
    while i < count {
        unsafe { ptr::write_volatile(dst.add(i), val as u8) };
        i += 1;
    }
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcpy(dst: *mut u8, src: *const u8, count: usize) -> *mut u8 {
    let mut i = 0;
    while i < count {
        unsafe { ptr::write_volatile(dst.add(i), ptr::read_volatile(src.add(i))) };
        i += 1;
    }
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memmove(dst: *mut u8, src: *const u8, count: usize) -> *mut u8 {
    if (dst as usize) <= (src as usize) {
        let mut i = 0;
        while i < count {
            unsafe { ptr::write_volatile(dst.add(i), ptr::read_volatile(src.add(i))) };
            i += 1;
        }
    } else {
        let mut i = count;
        while i > 0 {
            i -= 1;
            unsafe { ptr::write_volatile(dst.add(i), ptr::read_volatile(src.add(i))) };
        }
    }
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcmp(a: *const u8, b: *const u8, count: usize) -> i32 {
    let mut i = 0;
    while i < count {
        let av = unsafe { ptr::read_volatile(a.add(i)) };
        let bv = unsafe { ptr::read_volatile(b.add(i)) };
        if av != bv {
            return i32::from(av) - i32::from(bv);
        }
        i += 1;
    }
    0
}

unsafe fn write_stdout(msg: &[u8]) {
    unsafe {
        let h_out = GetStdHandle(STD_OUTPUT_HANDLE);
        if h_out.is_null() || h_out == INVALID_HANDLE_VALUE {
            return;
        }
        let mut written = 0u32;
        WriteFile(
            h_out,
            msg.as_ptr(),
            msg.len() as u32,
            &mut written,
            ptr::null_mut(),
        );
        FlushFileBuffers(h_out);
    }
}

unsafe fn write_i32_line(prefix: &[u8], val: i32) {
    let mut buf = [0u8; 64];
    let mut pos = 0usize;
    while pos < prefix.len() && pos < 48 {
        buf[pos] = prefix[pos];
        pos += 1;
    }
    let mut v = val as i64;
    if v < 0 {
        buf[pos] = b'-';
        pos += 1;
        v = -v;
    }
    let mut digits = [0u8; 16];
    let mut dlen = 0usize;
    if v == 0 {
        digits[0] = b'0';
        dlen = 1;
    } else {
        while v > 0 && dlen < digits.len() {
            digits[dlen] = b'0' + (v % 10) as u8;
            dlen += 1;
            v /= 10;
        }
    }
    while dlen > 0 && pos < 62 {
        dlen -= 1;
        buf[pos] = digits[dlen];
        pos += 1;
    }
    buf[pos] = b'\n';
    pos += 1;
    unsafe { write_stdout(&buf[..pos]) };
}

fn ascii_lower(u: u16) -> u16 {
    if u >= u16::from(b'A') && u <= u16::from(b'Z') {
        u + 32
    } else {
        u
    }
}

fn wide_eq_ignore_ascii_case(a: &[u16], b: &[u16]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if ascii_lower(a[i]) != ascii_lower(b[i]) {
            return false;
        }
        i += 1;
    }
    true
}

unsafe fn find_process_id_by_name(target: &[u16]) -> Option<u32> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let entry = &mut *ptr::addr_of_mut!(PROC_ENTRY);
        entry.dw_size = mem::size_of::<ProcessEntry32W>() as u32;
        let mut found: Option<u32> = None;
        if Process32FirstW(snap, entry as *mut ProcessEntry32W) != 0 {
            loop {
                let mut len = 0usize;
                while len < entry.sz_exe_file.len() && entry.sz_exe_file[len] != 0 {
                    len += 1;
                }
                let name = &entry.sz_exe_file[..len];
                if wide_eq_ignore_ascii_case(name, target) {
                    found = Some(entry.th32_process_id);
                    break;
                }
                if Process32NextW(snap, entry as *mut ProcessEntry32W) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        found
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn mainCRTStartup() -> ! {
    unsafe {
        let raw_ptr = GetCommandLineW();
        if raw_ptr.is_null() {
            ExitProcess(ERR_BAD_ARGS);
        }
        let raw_len_i32 = lstrlenW(raw_ptr);
        if raw_len_i32 <= 0 {
            ExitProcess(ERR_BAD_ARGS);
        }
        let raw_slice = slice::from_raw_parts(raw_ptr, raw_len_i32 as usize);
        let mut parser = Win32CmdParser::new(raw_slice);

        let arg_loader = &mut *ptr::addr_of_mut!(ARG_LOADER);
        let arg_dll = &mut *ptr::addr_of_mut!(ARG_DLL);
        let arg_target = &mut *ptr::addr_of_mut!(ARG_TARGET);
        let arg_timeout = &mut *ptr::addr_of_mut!(ARG_TIMEOUT);
        let scratch = &mut *ptr::addr_of_mut!(SCRATCH);

        // Skip argv[0].
        if parser.next_arg(scratch).is_err() {
            ExitProcess(ERR_BAD_ARGS);
        }

        loop {
            match parser.next_arg(scratch) {
                Ok(true) => {}
                Ok(false) => break,
                Err(code) => ExitProcess(code),
            }
            if wide_eq_ascii(scratch.as_slice(), "--loader") {
                match parser.next_arg(arg_loader) {
                    Ok(true) => {}
                    Ok(false) => ExitProcess(ERR_BAD_ARGS),
                    Err(code) => ExitProcess(code),
                }
            } else if wide_eq_ascii(scratch.as_slice(), "--dll") {
                match parser.next_arg(arg_dll) {
                    Ok(true) => {}
                    Ok(false) => ExitProcess(ERR_BAD_ARGS),
                    Err(code) => ExitProcess(code),
                }
            } else if wide_eq_ascii(scratch.as_slice(), "--target") {
                match parser.next_arg(arg_target) {
                    Ok(true) => {}
                    Ok(false) => ExitProcess(ERR_BAD_ARGS),
                    Err(code) => ExitProcess(code),
                }
            } else if wide_eq_ascii(scratch.as_slice(), "--timeout") {
                match parser.next_arg(arg_timeout) {
                    Ok(true) => {}
                    Ok(false) => ExitProcess(ERR_BAD_ARGS),
                    Err(code) => ExitProcess(code),
                }
            } else {
                ExitProcess(ERR_BAD_ARGS);
            }
        }

        if arg_loader.is_empty() || arg_dll.is_empty() || arg_target.is_empty() {
            write_stdout(b"XXMI_ERR:BAD_ARGS\n");
            ExitProcess(ERR_BAD_ARGS);
        }

        let timeout_secs: u32 = if arg_timeout.is_empty() {
            60
        } else {
            match parse_wide_u32(arg_timeout.as_slice()) {
                Some(v) if (1..=600).contains(&v) => v,
                _ => 60,
            }
        };

        let loader = LoadLibraryW(arg_loader.as_ptr());
        if loader.is_null() {
            write_stdout(b"XXMI_ERR:LoadLibraryW\n");
            ExitProcess(ERR_LOAD_LIBRARY);
        }

        let inject_addr = GetProcAddress(loader, b"Inject\0".as_ptr());
        if inject_addr.is_null() {
            write_stdout(b"XXMI_ERR:GetProcAddress\n");
            FreeLibrary(loader);
            ExitProcess(ERR_PROC_ADDR);
        }

        let inject_fn: InjectFn = mem::transmute(inject_addr);

        // Signal launcher immediately so it spawns the game process now.
        write_stdout(b"XXMI_HOOK_READY\n");

        // Poll for target process every 50ms up to timeout_secs, then inject via 3dmloader.dll::Inject.
        let max_iters = timeout_secs.saturating_mul(20);
        let mut iter = 0u32;
        let mut target_pid: Option<u32> = None;
        while iter < max_iters {
            if let Some(pid) = find_process_id_by_name(arg_target.as_slice()) {
                target_pid = Some(pid);
                break;
            }
            Sleep(50);
            iter += 1;
        }

        let Some(mut pid) = target_pid else {
            write_stdout(b"XXMI_ERR:TargetTimeout\n");
            FreeLibrary(loader);
            ExitProcess(ERR_TARGET_TIMEOUT);
        };

        // Allow Wine a brief moment to finish mapping ntdll/kernel32 in the newly spawned process,
        // and retry if the process is still initializing or respawns.
        Sleep(150);
        let mut last_rc: i32 = -1;
        let mut attempt = 0u32;
        while attempt < 8 {
            if let Some(current_pid) = find_process_id_by_name(arg_target.as_slice()) {
                pid = current_pid;
            }
            let rc = inject_fn(pid, arg_dll.as_ptr(), 15);
            if rc == 0 {
                FreeLibrary(loader);
                write_stdout(b"XXMI_INJECTED\n");
                ExitProcess(0);
            }
            last_rc = rc;
            write_i32_line(b"XXMI_RETRY:Inject=", rc);
            Sleep(250);
            attempt += 1;
        }

        FreeLibrary(loader);
        write_i32_line(b"XXMI_ERR:Inject=", last_rc);
        ExitProcess(ERR_INJECT);
    }
}
