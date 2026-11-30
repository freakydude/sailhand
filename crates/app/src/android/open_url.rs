//! Opens an address in the browser: `Intent.ACTION_VIEW`, as a link in any app does. For an APK the browser
//! downloads it and Android offers to install it. The Java calls run on a thread of their own.

use super::current_activity;
use jni::errors::Error as JniError;
use jni::objects::JObject;
use jni::{Env, JValue, JavaVM, jni_sig, jni_str};

/// Opens `url` on a thread of its own and calls `done` there with why it did not open, if it did not.
pub(crate) fn start(url: String, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    let spawned = std::thread::Builder::new().name("open-url".to_owned()).spawn(move || {
        let result = open(&url).inspect_err(|error| log::warn!("cannot open {url}: {error}"));
        done(result);
    });
    if let Err(error) = spawned {
        log::warn!("opening the address did not start: {error}");
    }
}

fn open(url: &str) -> Result<(), String> {
    let app = current_activity().ok_or("no activity")?;
    // SAFETY: both pointers belong to the current activity, whose button asked to open the address; `app` keeps the
    // glue alive, and Android destroys the activity only after it left the screen.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity_ptr = app.activity_as_ptr();
    vm.attach_current_thread(|env| {
        // SAFETY: the activity is a global reference kept alive by `AndroidApp`; this is only a borrowed handle.
        let activity = unsafe { JObject::from_raw(env, activity_ptr.cast()) };
        let viewed = view(env, &activity, url);
        // No app for the address throws `ActivityNotFoundException`; the error above reports it.
        if env.exception_check() {
            env.exception_clear();
        }
        viewed
    })
    .map_err(|error: JniError| error.to_string())
}

fn view(env: &mut Env, activity: &JObject, url: &str) -> Result<(), JniError> {
    let text = env.new_string(url)?;
    let uri = env
        .call_static_method(
            jni_str!("android/net/Uri"),
            jni_str!("parse"),
            jni_sig!((uriString: java.lang.String) -> android.net.Uri),
            &[JValue::Object(&text)],
        )?
        .l()?;
    let action = env.new_string("android.intent.action.VIEW")?;
    let intent = env.new_object(
        jni_str!("android/content/Intent"),
        jni_sig!((action: java.lang.String, uri: android.net.Uri) -> void),
        &[JValue::Object(&action), JValue::Object(&uri)],
    )?;
    env.call_method(
        activity,
        jni_str!("startActivity"),
        jni_sig!((intent: android.content.Intent) -> void),
        &[JValue::Object(&intent)],
    )?;
    Ok(())
}
