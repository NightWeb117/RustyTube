// RustyTube for Meta Quest: Android starts the app here. The app itself is ../../src.
#[path = "../../src/main.rs"]
#[allow(dead_code, unused_imports, unused_variables, unused_mut)]
mod app;

use winit::platform::android::activity::AndroidApp;

#[no_mangle]
fn android_main(a: AndroidApp) {
    app::android_run(a);
}
