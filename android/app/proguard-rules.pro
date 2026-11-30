# The library calls FileProvider.getUriForFile over JNI; R8 cannot see that call.
-keep class androidx.core.content.FileProvider {
    public static android.net.Uri getUriForFile(android.content.Context, java.lang.String, java.io.File);
}
