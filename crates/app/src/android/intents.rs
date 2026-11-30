//! Hands work to other apps with an `Intent`, as Java code would: an address to the browser. The Java calls run on a
//! thread of their own.

use super::current_activity;
use jni::errors::Error as JniError;
use jni::objects::JObject;
use jni::{Env, JValue, JavaVM, jni_sig, jni_str};

/// Opens `url` in the browser; `done` learns on the thread whether it opened.
pub(crate) fn open_url(url: String, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    run("open-url", done, move |env, activity| view_url(env, activity, &url));
}

fn run(
    name: &str,
    done: impl FnOnce(Result<(), String>) + Send + 'static,
    call: impl FnOnce(&mut Env, &JObject) -> Result<(), JniError> + Send + 'static,
) {
    let thread_name = name.to_owned();
    let spawned = std::thread::Builder::new().name(thread_name.clone()).spawn(move || {
        let result = with_activity(call).inspect_err(|error| log::warn!("{thread_name} failed: {error}"));
        done(result);
    });
    if let Err(error) = spawned {
        log::warn!("{name} did not start: {error}");
    }
}

fn with_activity(call: impl FnOnce(&mut Env, &JObject) -> Result<(), JniError>) -> Result<(), String> {
    let app = current_activity().ok_or("no activity")?;
    // SAFETY: both pointers belong to the current activity, whose button asked for this; `app` keeps the glue alive,
    // and Android destroys the activity only after it left the screen.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity_ptr = app.activity_as_ptr();
    vm.attach_current_thread(|env| {
        // SAFETY: the activity is a global reference kept alive by `AndroidApp`; this is only a borrowed handle.
        let activity = unsafe { JObject::from_raw(env, activity_ptr.cast()) };
        let result = call(env, &activity);
        // E.g. `ActivityNotFoundException` without a browser; the error above reports it.
        if env.exception_check() {
            env.exception_clear();
        }
        result
    })
    .map_err(|error: JniError| error.to_string())
}

fn view_url(env: &mut Env, activity: &JObject, url: &str) -> Result<(), JniError> {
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
    start_activity(env, activity, &intent)
}

fn start_activity(env: &mut Env, activity: &JObject, intent: &JObject) -> Result<(), JniError> {
    env.call_method(
        activity,
        jni_str!("startActivity"),
        jni_sig!((intent: android.content.Intent) -> void),
        &[JValue::Object(intent)],
    )?;
    Ok(())
}
