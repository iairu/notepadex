# eframe 0.38.1, changed

This is [eframe](https://github.com/emilk/egui/tree/main/crates/eframe) 0.38.1
from crates.io. The workspace's `Cargo.toml` uses it in place of the published
one. A few things are different, marked `NotepadEX:`. When the graphics driver is
updated or crashes, the window stays and its drawing is made again
(`src/native/reset.rs`):

- The first OpenGL context asked for is a robust one, which tells of resets.
  Without that, NVIDIA's driver ends the whole program
  (`context_attributes_to_try`).
- OpenGL is asked at most four times a second whether there was a reset. With
  DirectX 12, wgpu and Windows are asked. A context that cannot be made current
  and a picture that cannot be shown count as one too; the published version
  panics or ends the program (`change_gl_context`, `run_ui_and_paint`).
- After a reset the context or device, the surfaces of all windows and egui's
  painter are made again, for 20 seconds if need be (`survive_reset`).
- `App::on_graphics_reset` tells the program, as every texture is gone.
  When it did not work, `Error::GraphicsLost` ends the event loop.
- `simulate_graphics_reset` is for tests.

On Windows, `NativeOptions::early_window` is called with the first window before
the graphics driver is loaded, so that it can be shown meanwhile
(`epi_integration::early_window`, `GlutinWindowContext::new`, and
`WgpuWinitApp::resumed`). AccessKit gets the window before that, as it has to.

`NativeOptions::last_window` is the place of the first window, for a program that
stores it itself, without the `persistence` feature. On Linux the position is set
in pixels, and left out when the monitor is gone
(`epi_integration::viewport_builder`, `apply_window_settings`).

`set_pace` draws the main window at a steady rate, whether or not something asks
for it, or not more often than a limit (`src/native/pace.rs`). The frames of a
steady rate are at fixed times. Keys and clicks get a frame of their own at once,
while the pointer and the wheel wait for the next one (`WinitAppWrapper` in
`src/native/run.rs`). On Windows and macOS, and for high rates everywhere, these
frames are not made to wait for the screen, so that none queue up in the driver
(`sync_swap_interval`, and the present mode in `wgpu_integration.rs`).

`draw_wgpu_with` lets the program draw the frames of every window with wgpu by
itself, before they are painted: `crates/notepadex/src/repaint/directx.rs` draws
only what changed (`src/native/draw_wgpu.rs`).

`NOTEPADEX_FRAME_LOG` writes down when each frame began and was shown, for
`bench/latency.py` (`src/native/frame_log.rs`).

`Frame::info().cpu_usage` leaves out the time that windows drawn within the frame
(immediate viewports) waited for the screen, as it does for the window itself
(`stopwatch::waited`).

A main window that is minimized or covered runs its ui, without painting it, from
when it is asked to close (`EpiIntegration::closes_unseen`). Otherwise only
`App::logic` runs, and the window closed without the app being asked.

While the Windows key (Super) is held on Windows and Linux, the events of the
wheel have `mac_cmd`, as they have in a browser: egui has no name for that key.
On Windows a key that does nothing is pressed then, so that the Start menu does
not open when the Windows key is let go (`EpiIntegration::on_window_event`,
`keep_start_menu_closed`).

Shift and the `-` key are `Key::Minus` on every keyboard. egui has no name for `_`
and took the key of that place on a US keyboard, so Ctrl+Shift+- was Ctrl+Shift+/
on Slovak, Czech, German and other ones (`shifted_minus` in
`src/native/epi_integration.rs`).

A key goes up under the name it went down with (`src/held_keys.rs`, on the web
too). Its name depends on Shift and AltGr: `?` let go after Shift was `/`, so egui
held the `?` down until the window lost the focus, and Alt alone no longer
reached the menu bar.

When a newer version does this, remove this folder and the line in
`[patch.crates-io]`.
