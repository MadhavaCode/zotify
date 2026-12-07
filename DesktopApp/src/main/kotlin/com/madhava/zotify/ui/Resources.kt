package com.madhava.zotify.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.painter.BitmapPainter
import androidx.compose.ui.graphics.painter.Painter
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.rememberVectorPainter
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.loadImageBitmap
import androidx.compose.ui.res.loadXmlImageVector
import java.util.concurrent.ConcurrentHashMap
import org.xml.sax.InputSource

private val vectors = ConcurrentHashMap<String, ImageVector>()
private val bitmaps = ConcurrentHashMap<String, ImageBitmap>()

/**
 * Draws a resource from src/main/resources: an Android vector (.xml, the same icon files as the
 * phone app) or a picture. Each file is read once for the whole app, however many rows show it.
 */
@Composable
fun painterResource(path: String): Painter =
    if (path.endsWith(".xml")) {
        val density = LocalDensity.current
        rememberVectorPainter(vectors.getOrPut(path) { stream(path).use { loadXmlImageVector(InputSource(it), density) } })
    } else {
        remember(path) { BitmapPainter(imageResource(path)) }
    }

/** A picture from src/main/resources, decoded once. */
fun imageResource(path: String): ImageBitmap =
    bitmaps.getOrPut(path) { stream(path).use(::loadImageBitmap) }

private fun stream(path: String) =
    checkNotNull(com.madhava.zotify.R::class.java.classLoader.getResourceAsStream(path)) { "Missing resource $path" }
