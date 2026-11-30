//! Hands work to other apps with an `Intent`, as Java code would: an address to the browser, a downloaded update to
//! Android's installer. The Java calls run on a thread of their own.

use super::current_activity;
use jni::errors::Error as JniError;
use jni::objects::{JClass, JObject, JString};
use jni::{Env, JValue, JavaVM, jni_sig, jni_str};
use std::path::{Path, PathBuf};

/// `Intent.FLAG_GRANT_READ_URI_PERMISSION`: the installer may read the package through the FileProvider.
const FLAG_GRANT_READ_URI_PERMISSION: i32 = 0x0000_0001;
const APK_MIME_TYPE: &str = "application/vnd.android.package-archive";
/// `android:authorities` of the FileProvider in the manifest, after the package name.
const UPDATES_AUTHORITY_SUFFIX: &str = ".updates";

/// Opens `url` in the browser; `done` learns on the thread whether it opened.
pub(crate) fn open_url(url: String, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    run("open-url", done, move |env, activity| view_url(env, activity, &url));
}

/// Shows Android's installer for the package `file` (in `files/updates`). Android asks to allow installing apps from
/// Sailhand the first time and confirms the update itself.
pub(crate) fn install_package(file: PathBuf, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    run("install-package", done, move |env, activity| install(env, activity, &file));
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

fn install(env: &mut Env, activity: &JObject, file: &Path) -> Result<(), JniError> {
    let uri = provider_uri(env, activity, file)?;
    let action = env.new_string("android.intent.action.VIEW")?;
    let intent = env.new_object(
        jni_str!("android/content/Intent"),
        jni_sig!((action: java.lang.String) -> void),
        &[JValue::Object(&action)],
    )?;
    let mime_type = env.new_string(APK_MIME_TYPE)?;
    env.call_method(
        &intent,
        jni_str!("setDataAndType"),
        jni_sig!((data: android.net.Uri, mime_type: java.lang.String) -> android.content.Intent),
        &[JValue::Object(&uri), JValue::Object(&mime_type)],
    )?;
    env.call_method(
        &intent,
        jni_str!("addFlags"),
        jni_sig!((flags: jint) -> android.content.Intent),
        &[JValue::Int(FLAG_GRANT_READ_URI_PERMISSION)],
    )?;
    start_activity(env, activity, &intent)
}

/// `FileProvider.getUriForFile(activity, "<package>.updates", file)`. The class comes from the app's own class loader:
/// on a thread attached from native code, `FindClass` only sees the system's classes.
fn provider_uri<'local>(env: &mut Env<'local>, activity: &JObject, file: &Path) -> Result<JObject<'local>, JniError> {
    let loader =
        env.call_method(activity, jni_str!("getClassLoader"), jni_sig!(() -> java.lang.ClassLoader), &[])?.l()?;
    let class_name = env.new_string("androidx.core.content.FileProvider")?;
    let class = env
        .call_method(
            &loader,
            jni_str!("loadClass"),
            jni_sig!((name: java.lang.String) -> java.lang.Class),
            &[JValue::Object(&class_name)],
        )?
        .l()?;
    let class = env.cast_local::<JClass>(class)?;
    let package = env.call_method(activity, jni_str!("getPackageName"), jni_sig!(() -> java.lang.String), &[])?.l()?;
    let package = env.cast_local::<JString>(package)?.try_to_string(env)?;
    let authority = env.new_string(format!("{package}{UPDATES_AUTHORITY_SUFFIX}"))?;
    let path = env.new_string(file.to_string_lossy())?;
    let java_file = env.new_object(
        jni_str!("java/io/File"),
        jni_sig!((pathname: java.lang.String) -> void),
        &[JValue::Object(&path)],
    )?;
    env.call_static_method(
        &class,
        jni_str!("getUriForFile"),
        jni_sig!((context: android.content.Context, authority: java.lang.String, file: java.io.File) -> android.net.Uri),
        &[JValue::Object(activity), JValue::Object(&authority), JValue::Object(&java_file)],
    )?
    .l()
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
