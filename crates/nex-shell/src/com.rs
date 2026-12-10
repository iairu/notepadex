//! The COM server: a class factory and the `IExplorerCommand` it makes.

use std::ffi::c_void;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows::core::{implement, Interface, Ref, BOOL, GUID, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_NOTIMPL, E_POINTER,
    HMODULE, MAX_PATH, S_FALSE, S_OK,
};
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx, IClassFactory, IClassFactory_Impl};
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Win32::System::Threading::{
    CreateProcessW, CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION, STARTUPINFOW,
};
use windows::Win32::UI::Shell::{
    IEnumExplorerCommand, IExplorerCommand, IExplorerCommand_Impl, IShellItemArray, SHStrDupW,
    ECF_DEFAULT, ECS_ENABLED, SIGDN_FILESYSPATH,
};

/// Objects alive in this DLL, for `DllCanUnloadNow`.
static OBJECTS: AtomicUsize = AtomicUsize::new(0);

fn clsid() -> GUID {
    GUID::from_u128(crate::CLSID_U128)
}

/// The folder this DLL was loaded from, where `notepadex.exe` is too.
fn install_dir() -> Option<PathBuf> {
    static ANCHOR: u8 = 0;
    let mut module = HMODULE::default();
    // SAFETY: the address is inside this DLL, and the flags ask for no
    // reference, so nothing has to be released.
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(&ANCHOR as *const u8 as *const u16),
            &mut module,
        )
        .ok()?;
    }
    let mut buf = vec![0u16; MAX_PATH as usize];
    loop {
        // SAFETY: the buffer is writable for its whole length.
        let len = unsafe { GetModuleFileNameW(Some(module), &mut buf) } as usize;
        if len == 0 {
            return None;
        }
        if len < buf.len() {
            let path = PathBuf::from(std::ffi::OsString::from_wide(&buf[..len]));
            return path.parent().map(PathBuf::from);
        }
        buf.resize(buf.len() * 2, 0);
    }
}

fn program() -> Option<PathBuf> {
    Some(install_dir()?.join(crate::PROGRAM))
}

/// A string Explorer frees with `CoTaskMemFree`.
fn co_string(s: &str) -> windows::core::Result<PWSTR> {
    let wide: Vec<u16> = s.encode_utf16().chain(Some(0)).collect();
    // SAFETY: the string ends with a nul.
    unsafe { SHStrDupW(PCWSTR(wide.as_ptr())) }
}

/// The file system paths of the selected items. Items that have none (a
/// file inside a zip, a phone) are left out.
fn selected_files(items: Option<&IShellItemArray>) -> Vec<String> {
    let Some(items) = items else {
        return Vec::new();
    };
    // SAFETY: plain COM calls on a live array; every returned string is
    // freed after it is copied.
    unsafe {
        let count = items.GetCount().unwrap_or(0);
        let mut files = Vec::with_capacity(count as usize);
        for i in 0..count {
            let Ok(item) = items.GetItemAt(i) else {
                continue;
            };
            let Ok(name) = item.GetDisplayName(SIGDN_FILESYSPATH) else {
                continue;
            };
            if let Ok(path) = name.to_string() {
                files.push(path);
            }
            CoTaskMemFree(Some(name.0 as *const c_void));
        }
        files
    }
}

/// Starts NotepadEX with the files.
fn launch(files: &[String]) -> windows::core::Result<()> {
    let program = program().ok_or_else(|| windows::core::Error::from(E_FAIL))?;
    let program = program.to_string_lossy().into_owned();
    let mut line: Vec<u16> = crate::command_line(&program, files)
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let app: Vec<u16> = program.encode_utf16().chain(Some(0)).collect();
    let startup = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: both strings end with a nul and the command line is writable,
    // as CreateProcessW wants.
    unsafe {
        CreateProcessW(
            PCWSTR(app.as_ptr()),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_UNICODE_ENVIRONMENT,
            None,
            PCWSTR::null(),
            &startup,
            &mut info,
        )?;
        let _ = CloseHandle(info.hThread);
        let _ = CloseHandle(info.hProcess);
    }
    Ok(())
}

/// The "Edit with NotepadEX" command.
#[implement(IExplorerCommand)]
pub struct EditCommand;

impl EditCommand {
    pub fn new() -> Self {
        OBJECTS.fetch_add(1, Ordering::SeqCst);
        EditCommand
    }
}

impl Default for EditCommand {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for EditCommand {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, Ordering::SeqCst);
    }
}

impl IExplorerCommand_Impl for EditCommand_Impl {
    fn GetTitle(&self, _items: Ref<IShellItemArray>) -> windows::core::Result<PWSTR> {
        co_string(crate::TITLE)
    }

    /// The icon of `notepadex.exe`, the NotepadEX logo.
    fn GetIcon(&self, _items: Ref<IShellItemArray>) -> windows::core::Result<PWSTR> {
        let program = program().ok_or_else(|| windows::core::Error::from(E_FAIL))?;
        co_string(&format!("{},0", program.display()))
    }

    fn GetToolTip(&self, _items: Ref<IShellItemArray>) -> windows::core::Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }

    fn GetCanonicalName(&self) -> windows::core::Result<GUID> {
        Ok(clsid())
    }

    fn GetState(&self, _items: Ref<IShellItemArray>, _slow_ok: BOOL) -> windows::core::Result<u32> {
        Ok(ECS_ENABLED.0 as u32)
    }

    fn Invoke(
        &self,
        items: Ref<IShellItemArray>,
        _bind: Ref<IBindCtx>,
    ) -> windows::core::Result<()> {
        let files = selected_files(items.as_ref());
        if files.is_empty() {
            return Ok(());
        }
        launch(&files)
    }

    fn GetFlags(&self) -> windows::core::Result<u32> {
        Ok(ECF_DEFAULT.0 as u32)
    }

    fn EnumSubCommands(&self) -> windows::core::Result<IEnumExplorerCommand> {
        Err(E_NOTIMPL.into())
    }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<windows::core::IUnknown>,
        iid: *const GUID,
        object: *mut *mut c_void,
    ) -> windows::core::Result<()> {
        if object.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: checked for null above.
        unsafe { *object = std::ptr::null_mut() };
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let command: IExplorerCommand = EditCommand::new().into();
        // SAFETY: COM's QueryInterface contract; both pointers are valid.
        unsafe { command.query(iid, object).ok() }
    }

    fn LockServer(&self, lock: BOOL) -> windows::core::Result<()> {
        if lock.as_bool() {
            OBJECTS.fetch_add(1, Ordering::SeqCst);
        } else {
            OBJECTS.fetch_sub(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

/// COM asks the DLL for the factory of the class.
///
/// # Safety
///
/// Called by COM with valid pointers.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    class: *const GUID,
    iid: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if class.is_null() || iid.is_null() || object.is_null() {
        return E_POINTER;
    }
    *object = std::ptr::null_mut();
    if *class != clsid() {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let factory: IClassFactory = Factory.into();
    factory.query(iid, object)
}

/// COM asks whether the DLL can be unloaded.
#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECTS.load(Ordering::SeqCst) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_factory_makes_the_command() {
        let mut object = std::ptr::null_mut();
        let iid = IClassFactory::IID;
        // SAFETY: valid pointers.
        let hr = unsafe { DllGetClassObject(&clsid(), &iid, &mut object) };
        assert_eq!(hr, S_OK);
        // SAFETY: DllGetClassObject returned an IClassFactory.
        let factory = unsafe { IClassFactory::from_raw(object) };
        // SAFETY: plain COM call.
        let command: IExplorerCommand = unsafe { factory.CreateInstance(None) }.unwrap();
        unsafe {
            let title = command.GetTitle(None).unwrap();
            assert_eq!(title.to_string().unwrap(), crate::TITLE);
            CoTaskMemFree(Some(title.0 as *const c_void));
            let icon = command.GetIcon(None).unwrap();
            assert!(icon.to_string().unwrap().ends_with("notepadex.exe,0"));
            CoTaskMemFree(Some(icon.0 as *const c_void));
            assert_eq!(command.GetState(None, false).unwrap(), ECS_ENABLED.0 as u32);
            assert_eq!(command.GetCanonicalName().unwrap(), clsid());
            // Nothing selected: nothing to open, and no error.
            command.Invoke(None, None).unwrap();
        }
        drop(command);
        drop(factory);
        assert_eq!(DllCanUnloadNow(), S_OK);
    }

    #[test]
    fn other_classes_are_refused() {
        let mut object = std::ptr::null_mut();
        let iid = IClassFactory::IID;
        let other = GUID::from_u128(1);
        // SAFETY: valid pointers.
        let hr = unsafe { DllGetClassObject(&other, &iid, &mut object) };
        assert_eq!(hr, CLASS_E_CLASSNOTAVAILABLE);
        assert!(object.is_null());
    }
}
