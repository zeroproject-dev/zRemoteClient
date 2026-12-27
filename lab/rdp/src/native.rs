//! FFI ownership stays inside this module. Only small grayscale samples cross the ABI.
use super::*;
use std::{
    ffi::{CString, c_char, c_void},
    sync::{Mutex, OnceLock},
};

type Sample = unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32, i32) -> i32;
type Probe = unsafe extern "C" fn(
    *const c_char,
    u32,
    *const u8,
    *const c_char,
    *const c_char,
    *mut c_void,
    Sample,
) -> i32;
struct State {
    target: Target,
    start: Instant,
    measure: Mutex<Measure>,
}

unsafe extern "C" fn sample(state: *mut c_void, w: u32, h: u32, a: u32, b: u32, valid: i32) -> i32 {
    std::panic::catch_unwind(|| {
        // SAFETY: zrc_probe_v1 is synchronous, joins channel work before returning,
        // and passes the same non-null State reference. Never dereference a GDI buffer here.
        let state = unsafe { &*(state as *const State) };
        let (Ok(w), Ok(h)) = (u16::try_from(w), u16::try_from(h)) else {
            return 2;
        };
        let Ok(mut m) = state.measure.lock() else {
            return 2;
        };
        m.sample(
            &state.target,
            state.start,
            w,
            h,
            (valid != 0).then_some((a as u8, b as u8)),
        )
    })
    .unwrap_or(2)
}

pub async fn run(t: Target, adapter: PathBuf) -> Result<Measure> {
    tokio::task::spawn_blocking(move || {
        static LIB: OnceLock<libloading::Library> = OnceLock::new();
        let path = adapter.canonicalize()?;
        if LIB.get().is_none() {
            // SAFETY: the caller explicitly selects a trusted local build of this adapter.
            let lib = unsafe { libloading::Library::new(&path) }?;
            let _ = LIB.set(lib);
        }
        let lib = LIB.get().context("native adapter")?;
        // SAFETY: exported signature of lab/rdp/adapter.c. The module lives for the process.
        let probe = unsafe { lib.get::<Probe>(b"zrc_probe_v1\0")? };
        let host = CString::new(t.addr.ip().to_string())?;
        let user = CString::new(t.user.as_str())?;
        ensure!(!t.password.as_bytes().contains(&0), "invalid credential");
        let mut pass = Zeroizing::new(Vec::with_capacity(t.password.len() + 1));
        pass.extend_from_slice(t.password.as_bytes());
        pass.push(0);
        let state = State {
            target: t,
            start: Instant::now(),
            measure: Mutex::default(),
        };
        // SAFETY: strings, pin and state remain alive and stationary for this call.
        let code = unsafe {
            probe(
                host.as_ptr(),
                state.target.addr.port().into(),
                state.target.pin.as_ptr(),
                user.as_ptr(),
                pass.as_ptr().cast(),
                (&state as *const State).cast_mut().cast(),
                sample,
            )
        };
        let mut m = state
            .measure
            .into_inner()
            .map_err(|_| anyhow::anyhow!("callback failed"))?;
        m.connected = code == 0 || code <= -4;
        m.rejected = code == 3;
        if code < 0 {
            eprintln!("FreeRDP stage {code}");
        }
        Ok(m)
    })
    .await?
}
