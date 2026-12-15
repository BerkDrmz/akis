package app.akis.android.core

import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import androidx.core.content.FileProvider
import java.io.File
import java.io.FileNotFoundException
import java.io.InputStream
import java.io.OutputStream

/**
 * Q01: İndirilen dosyanın yeri.
 *
 * Android 10 ve sonrası: `İndirilenler/Akış` klasörü (MediaStore). Dosya inerken "bekleyen"
 * (`IS_PENDING`) kalır, başka uygulamalar görmez; bitince görünür olur. İzin gerekmez.
 * Android 8–9: uygulamanın kendi klasörü (`Android/data/.../files`); açma FileProvider ile.
 *
 * Yarım dosya aynı yerde kalır, böylece kaldığı yerden devam eder.
 */
class DownloadTargets(context: Context) {
    private val app = context.applicationContext
    private val resolver = app.contentResolver

    /** Öğenin yazılacağı yeri hazırlar; zaten varsa ve duruyorsa olduğu gibi döner. */
    fun ensure(item: DownloadItem, takenPaths: Set<String>): DownloadItem {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            if (item.contentUri != null && size(item) >= 0) return item
            val values = ContentValues().apply {
                put(MediaStore.Downloads.DISPLAY_NAME, item.name)
                put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/" + FOLDER)
                put(MediaStore.Downloads.IS_PENDING, 1)
            }
            val uri = resolver.insert(MediaStore.Downloads.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY), values)
                ?: throw FileNotFoundException("MediaStore")
            return item.copy(contentUri = uri.toString(), localPath = null, validator = null, downloadedBytes = 0L)
        }
        if (item.localPath != null) return item
        return item.copy(localPath = uniqueFile(item, takenPaths).absolutePath, validator = null, downloadedBytes = 0L)
    }

    /** Yarım ya da bitmiş dosyanın boyu; dosya yoksa -1. */
    fun size(item: DownloadItem): Long {
        item.contentUri?.let { u ->
            return runCatching { resolver.openFileDescriptor(Uri.parse(u), "r")?.use { it.statSize } }.getOrNull() ?: -1L
        }
        val f = item.localPath?.let(::File) ?: return -1L
        return if (f.exists()) f.length() else -1L
    }

    fun open(item: DownloadItem, append: Boolean): OutputStream {
        item.contentUri?.let { u ->
            return resolver.openOutputStream(Uri.parse(u), if (append) "wa" else "wt")
                ?: throw FileNotFoundException(u)
        }
        val f = File(item.localPath ?: throw FileNotFoundException("localPath"))
        f.parentFile?.mkdirs()
        return java.io.FileOutputStream(f, append)
    }

    fun openInput(item: DownloadItem): InputStream? {
        item.contentUri?.let { u -> return runCatching { resolver.openInputStream(Uri.parse(u)) }.getOrNull() }
        return item.localPath?.let(::File)?.takeIf { it.exists() }?.inputStream()
    }

    /** İndirme bitti: dosyayı görünür yapar, MediaStore'un verdiği son adı döndürür. */
    fun finish(item: DownloadItem): DownloadItem {
        val u = item.contentUri ?: return item
        val uri = Uri.parse(u)
        resolver.update(uri, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
        val name = runCatching {
            resolver.query(uri, arrayOf(MediaStore.Downloads.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) c.getString(0) else null
            }
        }.getOrNull()
        return if (name.isNullOrBlank()) item else item.copy(name = name)
    }

    /** Yarım dosyayı siler (bitmiş dosyalara dokunulmaz, çağıran karar verir). */
    fun delete(item: DownloadItem) {
        item.contentUri?.let { u -> runCatching { resolver.delete(Uri.parse(u), null, null) }; return }
        item.localPath?.let { File(it).delete() }
    }

    /** Başka bir uygulamada açmak / paylaşmak için okuma izni verilebilen adres. */
    fun shareUri(item: DownloadItem): Uri? {
        item.contentUri?.let { return Uri.parse(it) }
        val f = item.localPath?.let(::File)?.takeIf { it.exists() } ?: return null
        return runCatching { FileProvider.getUriForFile(app, app.packageName + ".files", f) }.getOrNull()
    }

    fun mimeType(item: DownloadItem): String =
        shareUri(item)?.let { runCatching { resolver.getType(it) }.getOrNull() }
            ?: android.webkit.MimeTypeMap.getSingleton()
                .getMimeTypeFromExtension(item.name.substringAfterLast('.', "").lowercase())
            ?: "application/octet-stream"

    private fun uniqueFile(item: DownloadItem, taken: Set<String>): File {
        val dir = app.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS) ?: File(app.filesDir, "downloads")
        val base = item.name.substringBeforeLast('.', item.name)
        val ext = item.name.substringAfterLast('.', "").let { if (it.isEmpty() || it == item.name) "" else ".$it" }
        var f = File(dir, item.name)
        var n = 2
        while ((f.exists() || f.absolutePath in taken) && n < 10_000) {
            f = File(dir, "$base ($n)$ext")
            n++
        }
        return f
    }

    companion object {
        const val FOLDER = "Akış"
    }
}
