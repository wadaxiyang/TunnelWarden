//! Single-instance guard and secondary-launch wakeup.

#[cfg(windows)]
mod imp {
    use std::thread::JoinHandle;
    use windows_sys::{
        Win32::{
            Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0},
            System::Threading::{
                CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent,
                WaitForMultipleObjects,
            },
        },
        core::w,
    };

    const MUTEX_NAME: *const u16 = w!("Local\\dev.tunnelwarden.app.single-instance");
    const WAKE_EVENT_NAME: *const u16 = w!("Local\\dev.tunnelwarden.app.wakeup");

    struct SendHandle(HANDLE);
    // SAFETY: Win32 kernel synchronization handles (events/mutexes) are safe to wait/signal across threads.
    unsafe impl Send for SendHandle {}

    pub struct SingleInstance {
        mutex: HANDLE,
        wake_event: HANDLE,
        stop_event: HANDLE,
        watcher: Option<JoinHandle<()>>,
    }

    impl SingleInstance {
        pub fn acquire() -> Result<Option<Self>, String> {
            unsafe {
                let mutex = CreateMutexW(std::ptr::null(), 0, MUTEX_NAME);
                if mutex.is_null() {
                    return Err(format!(
                        "Cannot create single-instance mutex: {}",
                        std::io::Error::last_os_error()
                    ));
                }
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let wake = OpenEventW(EVENT_MODIFY_STATE, 0, WAKE_EVENT_NAME);
                    if !wake.is_null() {
                        SetEvent(wake);
                        CloseHandle(wake);
                    }
                    CloseHandle(mutex);
                    return Ok(None);
                }
                let wake_event = CreateEventW(std::ptr::null(), 0, 0, WAKE_EVENT_NAME);
                let stop_event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
                if wake_event.is_null() || stop_event.is_null() {
                    if !wake_event.is_null() {
                        CloseHandle(wake_event);
                    }
                    if !stop_event.is_null() {
                        CloseHandle(stop_event);
                    }
                    CloseHandle(mutex);
                    return Err(format!(
                        "Cannot create wakeup event: {}",
                        std::io::Error::last_os_error()
                    ));
                }
                Ok(Some(Self {
                    mutex,
                    wake_event,
                    stop_event,
                    watcher: None,
                }))
            }
        }

        pub fn watch(&mut self, on_wakeup: impl Fn() + Send + 'static) {
            let wake = SendHandle(self.wake_event);
            let stop = SendHandle(self.stop_event);
            let handle = std::thread::Builder::new()
                .name("single-instance".into())
                .spawn(move || {
                    let wake = wake;
                    let stop = stop;
                    let handles = [wake.0, stop.0];
                    loop {
                        let res =
                            unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
                        if res == WAIT_OBJECT_0 {
                            on_wakeup();
                        } else {
                            break;
                        }
                    }
                })
                .ok();
            self.watcher = handle;
        }
    }

    impl Drop for SingleInstance {
        fn drop(&mut self) {
            unsafe {
                SetEvent(self.stop_event);
            }
            if let Some(handle) = self.watcher.take() {
                let _ = handle.join();
            }
            unsafe {
                CloseHandle(self.stop_event);
                CloseHandle(self.wake_event);
                CloseHandle(self.mutex);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub struct SingleInstance;
    impl SingleInstance {
        pub fn acquire() -> Result<Option<Self>, String> {
            Ok(Some(Self))
        }
        pub fn watch(&mut self, _on_wakeup: impl Fn() + Send + 'static) {}
    }
}

pub use imp::SingleInstance;
