package io.generalpawz.lafamilia.ui.kit

import android.content.Context
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.Crossfade
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.PhotoCamera
import androidx.compose.material.icons.filled.PhotoLibrary
import androidx.compose.material.icons.outlined.Image
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.core.content.FileProvider
import io.generalpawz.lafamilia.R
import io.generalpawz.lafamilia.ui.Scope
import java.io.ByteArrayOutputStream
import java.io.File
import kotlin.math.max
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** What tests wait to see gone. */
const val PHOTO_WAITS = "photo waits"

/** The longer side of a photo that is kept, in pixels: sharp on any phone, and a few hundred kilobytes. */
private const val LONGEST = 1800

/** Reads a picture no larger than it is needed. */
private fun decode(source: ImageDecoder.Source, longest: Int): Bitmap = ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
    decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
    val share = longest / max(info.size.width, info.size.height).toFloat()
    if (share < 1) decoder.setTargetSize((info.size.width * share).toInt().coerceAtLeast(1), (info.size.height * share).toInt().coerceAtLeast(1))
}

/** A picture as the family keeps it: upright, no larger than needed, and without where and when it was taken. */
private suspend fun shrink(context: Context, uri: Uri): ByteArray? = withContext(Dispatchers.IO) {
    runCatching {
        val bitmap = decode(ImageDecoder.createSource(context.contentResolver, uri), LONGEST)
        ByteArrayOutputStream().also { bitmap.compress(Bitmap.CompressFormat.JPEG, 84, it) }.toByteArray()
    }.getOrNull()
}

/** Ways to a new photo: the camera, or the phone's own pictures. Neither needs a permission. */
class PhotoSource(val camera: () -> Unit, val library: () -> Unit)

@Composable
fun rememberPhotoSource(onPhoto: suspend (ByteArray) -> Unit): PhotoSource {
    val context = LocalContext.current
    val coroutines = rememberCoroutineScope()
    // The camera writes into a file of the app's own; the name outlives a rotation.
    var taken by rememberSaveable { mutableStateOf<String?>(null) }
    fun take(uri: Uri?) {
        uri ?: return
        coroutines.launch {
            shrink(context, uri)?.let { onPhoto(it) }
            taken?.let { File(context.cacheDir, it).delete() }
            taken = null
        }
    }
    fun file(name: String): Uri = FileProvider.getUriForFile(context, "${context.packageName}.files", File(context.cacheDir, name))
    val camera = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { worked -> if (worked) take(taken?.let(::file)) }
    val library = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia(), ::take)
    return PhotoSource(
        camera = {
            val name = "camera/${System.currentTimeMillis()}.jpg"
            File(context.cacheDir, "camera").mkdirs()
            taken = name
            runCatching { camera.launch(file(name)) }
        },
        library = { library.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) },
    )
}

/** The photo with this name, from the phone or else from the server; a quiet ground until it is there. */
@Composable
fun Photo(
    scope: Scope,
    photo: String,
    modifier: Modifier = Modifier,
    contentScale: ContentScale = ContentScale.Crop,
    longest: Int = 1200,
    ground: Color = Look.tones.raised,
) {
    var shown by remember(photo) { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(photo, scope.state.online) {
        if (shown != null) return@LaunchedEffect
        val path = scope.model.quietly { core, space -> core.photoPath(space, photo) ?: core.fetchPhoto(space, photo) } ?: return@LaunchedEffect
        shown = withContext(Dispatchers.IO) {
            runCatching { decode(ImageDecoder.createSource(File(path)), longest).asImageBitmap() }.getOrNull()
        }
    }
    Box(modifier.background(ground), contentAlignment = Alignment.Center) {
        Crossfade(shown, label = "photo") { picture ->
            if (picture != null) {
                Image(picture, contentDescription = null, contentScale = contentScale, modifier = Modifier.fillMaxSize())
            } else {
                Box(Modifier.fillMaxSize().testTag(PHOTO_WAITS), contentAlignment = Alignment.Center) { Icon(Icons.Outlined.Image, contentDescription = null, tint = Look.tones.inkSoft) }
            }
        }
    }
}

/** A photo in a sheet: to look at, to take, to change, to take off again. Photos are named by the core; empty is none. */
@Composable
fun PhotoField(scope: Scope, photo: String, onChange: (String) -> Unit, modifier: Modifier = Modifier) {
    val source = rememberPhotoSource { bytes -> scope.model.read { core, space -> core.addPhoto(space, bytes) }?.let(onChange) }
    var viewing by remember { mutableStateOf(false) }
    if (photo.isNotEmpty()) {
        val look = stringResource(R.string.shell_photo_open)
        Box(modifier) {
            Photo(
                scope, photo,
                Modifier.fillMaxWidth().height(190.dp).clip(RoundedCornerShape(Radius.card)).clickable(role = Role.Button, onClickLabel = look) { viewing = true },
            )
            if (scope.canEdit) {
                RoundButton(Icons.Filled.Close, stringResource(R.string.shell_photo_remove), { onChange("") }, Modifier.align(Alignment.TopEnd).padding(Space.s))
            }
        }
    } else if (scope.canEdit) {
        Row(modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Space.s)) {
            SideButton(stringResource(R.string.shell_photo_take), source.camera, Modifier.weight(1f), icon = Icons.Filled.PhotoCamera)
            SideButton(stringResource(R.string.shell_photo_choose), source.library, Modifier.weight(1f), icon = Icons.Filled.PhotoLibrary)
        }
    }
    if (viewing) PhotoViewer(scope, photo, onDismiss = { viewing = false })
}

/** A small square photo at the start of a row. */
@Composable
fun Thumbnail(scope: Scope, photo: String, size: Dp = 46.dp) =
    Photo(scope, photo, Modifier.size(size).clip(RoundedCornerShape(14.dp)), longest = 256)

/** A photo over the whole screen, to read small print on: two fingers zoom, a tap closes it. */
@Composable
fun PhotoViewer(scope: Scope, photo: String, onDismiss: () -> Unit) {
    var zoom by remember { mutableFloatStateOf(1f) }
    var shift by remember { mutableStateOf(Offset.Zero) }
    Dialog(onDismiss, DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        Box(
            Modifier
                .fillMaxSize()
                .background(Color.Black)
                .pointerInput(Unit) {
                    detectTransformGestures { _, pan, change, _ ->
                        zoom = (zoom * change).coerceIn(1f, 6f)
                        val room = Offset(size.width * (zoom - 1) / 2, size.height * (zoom - 1) / 2)
                        shift = Offset((shift.x + pan.x).coerceIn(-room.x, room.x), (shift.y + pan.y).coerceIn(-room.y, room.y))
                    }
                }
                .pointerInput(Unit) {
                    detectTapGestures(
                        onDoubleTap = {
                            zoom = if (zoom > 1f) 1f else 2.5f
                            shift = Offset.Zero
                        },
                        onTap = { onDismiss() },
                    )
                },
        ) {
            Photo(
                scope, photo,
                Modifier.fillMaxSize().graphicsLayer(scaleX = zoom, scaleY = zoom, translationX = shift.x, translationY = shift.y),
                contentScale = ContentScale.Fit, longest = LONGEST, ground = Color.Black,
            )
            RoundButton(Icons.Filled.Close, stringResource(R.string.shell_close), onDismiss, Modifier.align(Alignment.TopEnd).safeDrawingPadding().padding(Space.m))
        }
    }
}
