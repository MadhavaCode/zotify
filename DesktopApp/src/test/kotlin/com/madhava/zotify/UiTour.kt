package com.madhava.zotify

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.pointer.PointerButton
import androidx.compose.ui.input.pointer.PointerButtons
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.unit.Density
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.LifecycleRegistry
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.viewmodel.compose.LocalViewModelStoreOwner
import com.madhava.zotify.data.SessionState
import com.madhava.zotify.ui.Shortcuts
import com.madhava.zotify.ui.ZotifyRoot
import com.madhava.zotify.ui.installImageLoader
import com.madhava.zotify.ui.theme.ZotifyTheme
import java.awt.Canvas
import java.io.File
import javax.swing.SwingUtilities
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.jetbrains.skia.EncodedImageFormat

/**
 * A development tool, not part of the app: runs the real Zotify UI offscreen and drives it
 * with commands, saving screenshots, so every screen can be checked without touching the
 * desktop (no window, no input to any other app).
 *
 * Run: `./gradlew uiTour -Ptour=<commands file> -Pshots=<folder>`. It reads the file as it
 * grows (append commands while it runs), one per line:
 *
 *     size 1600 1000          window size in dp (recreates the scene)
 *     wait 1500               let it run (animations, loading) for that many ms
 *     shot home               save <shots>/home.png
 *     click Library           click the element with that text or description (first match)
 *     click @640,420          click a point
 *     rclick Lemonade         right-click
 *     hover @640,420          move the mouse there
 *     scroll @640,420 5       wheel (positive = down)
 *     drag @x,y @x2,y2        press, move in steps, release
 *     type hello              type text into what has focus
 *     key Escape|Space|F5|CtrlF|AltLeft|Enter
 *     start                   start the player (restores the saved queue, paused)
 *     find Text               print where matching elements are
 *     frames 10000            for that many ms, draw only when the UI asks (as the window
 *                             does) and print how many frames it asked for
 *     quit
 *
 * Music stays silent (ZOTIFY_TEST_VOLUME=0 is set by the task). Don't run it while Zotify
 * itself is open: both would share the same queue with your other devices.
 *
 * Memory: every rendered frame is a native Skia image (~6 MB at 1600x1000) that the JVM's
 * garbage collector doesn't see, so each one is closed at once. An unclosed frame loop once
 * grew to 11 GB and the out-of-memory killer took the whole editor down with it. As a
 * backstop the tour also stops by itself after [IDLE_QUIT_MS] with no new commands, or if
 * the process grows past [MAX_RSS_MB].
 */
@OptIn(androidx.compose.ui.InternalComposeUiApi::class)
fun main(args: Array<String>) {
    val commands = File(args[0])
    val shots = File(args[1]).apply { mkdirs() }
    val container = AppContainer()
    installImageLoader(container.httpClient)

    val owner = object : ViewModelStoreOwner, LifecycleOwner {
        override val viewModelStore = ViewModelStore()
        val registry = LifecycleRegistry.createUnsafe(this).apply { currentState = Lifecycle.State.RESUMED }
        override val lifecycle: Lifecycle get() = registry
    }
    var width = 1600
    var height = 1000
    fun newScene() = ImageComposeScene(width, height, Density(1f), Dispatchers.Unconfined) {
        CompositionLocalProvider(LocalViewModelStoreOwner provides owner, LocalLifecycleOwner provides owner) {
            ZotifyTheme { ZotifyRoot(container, onQuit = { println("tour: quit asked") }) }
        }
    }
    // Everything that touches the scene runs on the Swing thread, as in the real window, so
    // the app's own coroutines (also on that thread) never change state mid-frame.
    fun <T> ui(block: () -> T): T {
        var result: Result<T>? = null
        SwingUtilities.invokeAndWait { result = runCatching(block) }
        return result!!.getOrThrow()
    }
    var scene = ui { newScene() }
    var clock = System.nanoTime()
    fun frame() = ui {
        clock = System.nanoTime()
        scene.render(clock).close()
    }
    fun run(ms: Long) {
        val end = System.nanoTime() + ms * 1_000_000
        do {
            frame()
            Thread.sleep(16)
        } while (System.nanoTime() < end)
    }
    var mouse = Offset(1f, 1f)
    fun pointer(type: PointerEventType, at: Offset, buttons: PointerButtons = PointerButtons(), button: PointerButton? = null, scroll: Offset = Offset.Zero) {
        mouse = at
        ui { scene.sendPointerEvent(type, at, scrollDelta = scroll, timeMillis = System.currentTimeMillis(), buttons = buttons, button = button) }
        frame()
    }

    fun nodes(): List<SemanticsNode> = ui {
        val all = mutableListOf<SemanticsNode>()
        fun walk(node: SemanticsNode) {
            all += node
            node.children.forEach(::walk)
        }
        scene.semanticsOwners.forEach { walk(it.rootSemanticsNode) }
        all
    }
    fun label(node: SemanticsNode): String {
        val text = node.config.getOrNull(SemanticsProperties.Text)?.joinToString(" ") { it.text }.orEmpty()
        val description = node.config.getOrNull(SemanticsProperties.ContentDescription)?.joinToString(" ").orEmpty()
        return listOf(text, description).filter { it.isNotEmpty() }.joinToString(" | ")
    }
    fun visible(rect: Rect) = rect.width > 0 && rect.height > 0 && rect.right > 0 && rect.bottom > 0 && rect.left < width && rect.top < height
    fun find(target: String): Rect? {
        val matches = nodes().filter { visible(it.boundsInRoot) }
        val exact = matches.firstOrNull { node ->
            node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == target } == true ||
                node.config.getOrNull(SemanticsProperties.ContentDescription)?.any { it == target } == true
        }
        return (exact ?: matches.firstOrNull { label(it).contains(target, ignoreCase = true) })?.boundsInRoot
    }
    fun point(arg: String): Offset? {
        if (arg.startsWith("@")) {
            val (x, y) = arg.drop(1).split(",").map { it.trim().toFloat() }
            return Offset(x, y)
        }
        return find(arg)?.center
    }
    fun click(at: Offset, button: PointerButton = PointerButton.Primary) {
        val pressed = if (button == PointerButton.Secondary) PointerButtons(isSecondaryPressed = true) else PointerButtons(isPrimaryPressed = true)
        pointer(PointerEventType.Move, at)
        pointer(PointerEventType.Press, at, pressed, button)
        Thread.sleep(60)
        pointer(PointerEventType.Release, at, PointerButtons(), button)
    }
    fun key(key: Key, ctrl: Boolean = false, alt: Boolean = false, codePoint: Int = 0) {
        val down = KeyEvent(key, KeyEventType.KeyDown, codePoint, isCtrlPressed = ctrl, isAltPressed = alt)
        val up = KeyEvent(key, KeyEventType.KeyUp, codePoint, isCtrlPressed = ctrl, isAltPressed = alt)
        // As the window does: shortcuts first, then the focused element, then the leftovers.
        ui {
            if (Shortcuts.preview?.invoke(down) != true && !scene.sendKeyEvent(down)) Shortcuts.key?.invoke(down)
            scene.sendKeyEvent(up)
        }
        frame()
    }
    fun type(text: String) {
        for (c in text) {
            val awt = java.awt.event.KeyEvent(Canvas(), java.awt.event.KeyEvent.KEY_TYPED, System.currentTimeMillis(), 0, java.awt.event.KeyEvent.VK_UNDEFINED, c)
            ui { scene.sendKeyEvent(KeyEvent(Key.Unknown, KeyEventType.Unknown, c.code, nativeEvent = awt)) }
            frame()
        }
    }

    var done = 0
    var lastCommandAt = System.nanoTime()
    while (true) {
        val rss = residentMb()
        if (rss > MAX_RSS_MB) {
            println("tour: STOPPED, using $rss MB (limit $MAX_RSS_MB)")
            break
        }
        val lines = commands.readLines()
        if (done >= lines.size) {
            if (System.nanoTime() - lastCommandAt > IDLE_QUIT_MS * 1_000_000) {
                println("tour: STOPPED, no new commands for ${IDLE_QUIT_MS / 1000} s")
                break
            }
            // Waiting for commands: no frames, just a look at the file now and then.
            Thread.sleep(100)
            continue
        }
        lastCommandAt = System.nanoTime()
        val line = lines[done++].trim()
        if (line.isEmpty() || line.startsWith("#")) continue
        val name = line.substringBefore(' ')
        val rest = line.substringAfter(' ', "")
        try {
            when (name) {
                "size" -> {
                    val (w, h) = rest.split(" ").map { it.toInt() }
                    width = w
                    height = h
                    ui {
                        scene.close()
                        scene = newScene()
                    }
                    run(300)
                }
                "wait" -> run(rest.toLong())
                "frames" -> {
                    val end = System.nanoTime() + rest.toLong() * 1_000_000
                    var count = 0
                    while (System.nanoTime() < end) {
                        if (ui { androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications(); scene.hasInvalidations() }) {
                            frame()
                            count++
                        }
                        Thread.sleep(8)
                    }
                    println("tour: $count frames in $rest ms")
                }
                "shot" -> {
                    val png = ui { scene.render(System.nanoTime()).use { it.encodeToData(EncodedImageFormat.PNG) } } ?: error("no image")
                    File(shots, "$rest.png").writeBytes(png.bytes)
                }
                "click" -> click(point(rest) ?: error("nothing called \"$rest\""))
                "rclick" -> click(point(rest) ?: error("nothing called \"$rest\""), PointerButton.Secondary)
                "hover" -> pointer(PointerEventType.Move, point(rest) ?: error("nothing called \"$rest\""))
                "scroll" -> {
                    val (where, amount) = rest.split(" ")
                    val at = point(where) ?: error("nothing at $where")
                    pointer(PointerEventType.Move, at)
                    pointer(PointerEventType.Scroll, at, scroll = Offset(0f, amount.toFloat()))
                }
                "drag" -> {
                    val (from, to) = rest.split(" ").map { point(it) ?: error("nothing at $it") }
                    pointer(PointerEventType.Move, from)
                    pointer(PointerEventType.Press, from, PointerButtons(isPrimaryPressed = true), PointerButton.Primary)
                    for (i in 1..20) {
                        pointer(PointerEventType.Move, from + (to - from) * (i / 20f), PointerButtons(isPrimaryPressed = true))
                        Thread.sleep(16)
                    }
                    pointer(PointerEventType.Release, to, PointerButtons(), PointerButton.Primary)
                }
                "type" -> type(rest)
                "key" -> when (rest) {
                    "Escape" -> key(Key.Escape)
                    "Space" -> key(Key.Spacebar, codePoint = ' '.code)
                    "Enter" -> key(Key.Enter, codePoint = '\n'.code)
                    "F5" -> key(Key.F5)
                    "CtrlF" -> key(Key.F, ctrl = true)
                    "AltLeft" -> key(Key.DirectionLeft, alt = true)
                    else -> error("unknown key $rest")
                }
                "start" -> runBlocking {
                    container.session.state.first { it is SessionState.LoggedIn }
                    container.mainScope.launch { container.queue.start() }
                }
                "find" -> nodes().filter { label(it).contains(rest, ignoreCase = true) }.forEach {
                    println("tour: found \"${label(it)}\" at ${it.boundsInRoot}")
                }
                "quit" -> break
                else -> error("unknown command")
            }
            println("tour: ok $line")
        } catch (e: Exception) {
            println("tour: FAILED $line: ${e.message}")
        }
    }
    runBlocking(Dispatchers.Main) {
        container.queue.pause()
        container.queue.saveNow()
    }
    runBlocking { container.sync.finish() }
    runBlocking(Dispatchers.Main) { container.engine.release() }
    ui { scene.close() }
    println("tour: finished")
    kotlin.system.exitProcess(0)
}

/** With no new commands for this long, the tour quits by itself. */
private const val IDLE_QUIT_MS = 120_000L

/** The tour quits if the process grows past this (resident memory). */
private const val MAX_RSS_MB = 2_500L

private fun residentMb(): Long =
    File("/proc/self/status").readLines().firstOrNull { it.startsWith("VmRSS:") }
        ?.filter { it.isDigit() }?.toLongOrNull()?.div(1024) ?: 0L
