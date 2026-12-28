use crate::{
    frame::Frame,
    vision::{self, Templates},
};
use anyhow::{ensure, Context, Result};
use libloading::os::windows::Library;
use std::{
    ffi::{c_char, c_int, c_void, CStr, CString},
    path::Path,
};
struct CropState {
    vision: Templates,
    frame: Option<Frame>,
}
type TclCmd = unsafe extern "C" fn(*mut c_void, *mut c_void, c_int, *const *const c_char) -> c_int;
unsafe extern "C" fn crop_command(
    data: *mut c_void,
    _interp: *mut c_void,
    argc: c_int,
    argv: *const *const c_char,
) -> c_int {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
        ensure!(argc >= 1, "missing Tcl command");
        let args: Vec<String> = unsafe { std::slice::from_raw_parts(argv, argc as usize) }
            .iter()
            .map(|p| unsafe { CStr::from_ptr(*p) }.to_string_lossy().into_owned())
            .collect();
        let state = unsafe { &mut *data.cast::<CropState>() };
        match args[0].as_str() {
            "rust_crop_load" => {
                ensure!(args.len() == 3, "missing image path");
                let f = state.vision.decode_image(Path::new(&args[1]))?;
                f.save_png(Path::new(&args[2]))?;
                state.frame = Some(f);
            }
            "rust_crop_preview" => {
                ensure!(args.len() == 8, "missing preview parameters");
                let f = state.frame.as_ref().context("no image loaded")?;
                let values: Vec<i32> = args[2..]
                    .iter()
                    .map(|x| x.parse())
                    .collect::<std::result::Result<_, _>>()?;
                let x = values[0];
                let y = values[1];
                let x2 = values[2];
                let y2 = values[3];
                let w = values[4];
                let h = values[5];
                ensure!(
                    x >= 0
                        && y >= 0
                        && x2 > x
                        && y2 > y
                        && x2 <= f.width as i32
                        && y2 <= f.height as i32
                        && w > 0
                        && h > 0
                        && w <= 4096
                        && h <= 4096,
                    "invalid preview region"
                );
                let f = vision::crop(f, (y, y2, x, x2));
                let bgr = state.vision.resize(
                    &f.bgr,
                    f.width as i32,
                    f.height as i32,
                    3,
                    w,
                    h,
                    w < (f.width as i32),
                );
                Frame {
                    width: w as u32,
                    height: h as u32,
                    bgr,
                }
                .save_png(Path::new(&args[1]))?;
            }
            _ => anyhow::bail!("unknown crop command"),
        }
        Ok(())
    }));
    match result {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            eprintln!("Crop: {e:#}");
            1
        }
        Err(_) => 1,
    }
}
pub fn run_gui(root: &Path, file: &str) -> Result<()> {
    let runtime = root.join("runtime");
    std::env::set_var("TCL_LIBRARY", runtime.join("_tcl_data"));
    std::env::set_var("TK_LIBRARY", runtime.join("_tk_data"));
    std::env::set_var("QUEST_RUST_ROOT", root);
    std::env::set_var("QUEST_RUST_EXE", std::env::current_exe()?);
    let script = std::fs::read_to_string(root.join(file))?;
    unsafe {
        let tcl = Library::load_with_flags(runtime.join("tcl86t.dll"), 0x100 | 0x1000)?;
        let tk = Library::load_with_flags(runtime.join("tk86t.dll"), 0x100 | 0x1000)?;
        let find = tcl.get::<unsafe extern "C" fn(*const c_char)>(b"Tcl_FindExecutable\0")?;
        let create = tcl.get::<unsafe extern "C" fn() -> *mut c_void>(b"Tcl_CreateInterp\0")?;
        let init = tcl.get::<unsafe extern "C" fn(*mut c_void) -> c_int>(b"Tcl_Init\0")?;
        let tk_init = tk.get::<unsafe extern "C" fn(*mut c_void) -> c_int>(b"Tk_Init\0")?;
        let evaluate =
            tcl.get::<unsafe extern "C" fn(*mut c_void, *const c_char, c_int, c_int) -> c_int>(
                b"Tcl_EvalEx\0",
            )?;
        let result = tcl
            .get::<unsafe extern "C" fn(*mut c_void) -> *const c_char>(b"Tcl_GetStringResult\0")?;
        let delete = tcl.get::<unsafe extern "C" fn(*mut c_void)>(b"Tcl_DeleteInterp\0")?;
        let command = tcl.get::<unsafe extern "C" fn(
            *mut c_void,
            *const c_char,
            TclCmd,
            *mut c_void,
            Option<unsafe extern "C" fn(*mut c_void)>,
        ) -> *mut c_void>(b"Tcl_CreateCommand\0")?;
        let name = CString::new(std::env::current_exe()?.to_string_lossy().as_bytes())?;
        find(name.as_ptr());
        let interp = create();
        anyhow::ensure!(!interp.is_null(), "Tcl_CreateInterp failed");
        let mut crop_state = if file == "crop.tcl" {
            Some(CropState {
                vision: Templates::load_backend(root)?,
                frame: None,
            })
        } else {
            None
        };
        let status = if init(interp) != 0 {
            1
        } else if tk_init(interp) != 0 {
            2
        } else {
            if let Some(state) = crop_state.as_mut() {
                for name in [
                    b"rust_crop_load\0".as_slice(),
                    b"rust_crop_preview\0".as_slice(),
                ] {
                    command(
                        interp,
                        name.as_ptr().cast(),
                        crop_command,
                        (state as *mut CropState).cast(),
                        None,
                    );
                }
            }
            evaluate(interp, script.as_ptr().cast(), script.len() as c_int, 0)
        };
        let message = if status != 0 {
            CStr::from_ptr(result(interp)).to_string_lossy().to_string()
        } else {
            String::new()
        };
        delete(interp);
        anyhow::ensure!(
            status == 0,
            "GUI initialization failed ({status}): {message}"
        );
        // Tcl/Tk may register process-exit callbacks. Keep the DLLs loaded until process exit.
        std::mem::forget(tk);
        std::mem::forget(tcl);
    }
    Ok(())
}
