package com.madhava.zotify

import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.Alignment
import androidx.compose.ui.awt.ComposeWindow
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.type
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Window
import androidx.compose.ui.window.WindowPosition
import androidx.compose.ui.window.application
import androidx.compose.ui.window.rememberWindowState
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.platform.LocalWindowInfo
import com.madhava.zotify.data.SessionState
import com.madhava.zotify.playback.LibC
import com.madhava.zotify.system.Mpris
import com.madhava.zotify.system.MprisControls
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import com.madhava.zotify.ui.Shortcuts
import com.madhava.zotify.ui.ZotifyRoot
import com.madhava.zotify.ui.installImageLoader
import com.madhava.zotify.ui.painterResource
import com.madhava.zotify.ui.theme.ZotifyTheme
import java.awt.Dimension
import java.awt.Toolkit
import java.awt.event.WindowEvent
import javax.swing.SwingUtilities
import kotlin.system.exitProcess
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.runBlocking

fun main() {
    useWindowClass("zotify")
    if (System.getProperty("compose.aot.training-run") == "true") return train()

    // Started side by side, to open faster: Skia's native library (the first frame needs it),
    // and the claim on Zotify's D-Bus name (single instance + media controls) while the app's
    // parts are built below. Whether another Zotify runs is still known before any window.
    Thread({ runCatching { org.jetbrains.skiko.Library.load() } }, "preload-skia").apply { isDaemon = true }.start()
    val claim = java.util.concurrent.CompletableFuture.supplyAsync {
        try {
            Claim.Got(Mpris.claim())
        } catch (e: Exception) {
            Claim.NoBus // No session bus: run without desktop media controls.
        }
    }

    // The app's parts are built in the background too, and the window opens at once: drawing
    // starts up (the slowest part) while they're made, and the page appears when they're ready.
    val ready = java.util.concurrent.CompletableFuture.supplyAsync {
        AppContainer().also { installImageLoader(it.httpClient) }
    }
    val host = WindowHost(ready)
    Thread({
        val mpris = when (val result = claim.get()) {
            Claim.NoBus -> null
            is Claim.Got -> result.mpris ?: run {
                // Only one Zotify: another one already runs (both started at the same moment;
                // the launcher normally catches this first). Show that one and stop here.
                try {
                    Mpris.raiseRunning()
                } catch (e: Exception) {
                    // It's closing as we start; nothing to show.
                }
                exitNow()
            }
        }
        host.mpris = mpris
        connectPlayback(ready.join(), mpris, host)
    }, "startup").start()
    host.run()
}

/** What became of the claim on Zotify's D-Bus name. */
private sealed interface Claim {
    /** [mpris] is null if another Zotify has the name. */
    class Got(val mpris: Mpris?) : Claim
    data object NoBus : Claim
}

/**
 * The build's training run (class data sharing, see build.gradle.kts): shows the real window
 * for a few seconds so the classes it uses get archived, then quits. No single-instance check,
 * no media controls, no playback, nothing shared with your other devices.
 */
private fun train() {
    // The D-Bus and C libraries are archived too: a connection opened and closed (no name
    // claimed, nothing called), and libc loaded.
    Mpris.warmUp()
    runCatching { LibC.instance }
    val container = AppContainer()
    installImageLoader(container.httpClient)
    application(exitProcessOnExit = false) {
        Window(
            onCloseRequest = ::exitApplication,
            state = rememberWindowState(size = DpSize(1280.dp, 820.dp)),
            title = "Zotify",
        ) {
            LaunchedEffect(Unit) {
                delay(TRAINING_MS)
                exitApplication()
            }
            ZotifyTheme { ZotifyRoot(container, onQuit = ::exitApplication) }
        }
    }
    exitProcess(0)
}

private const val TRAINING_MS = 8_000L

/**
 * Starts the player once you're signed in, and connects it to the desktop's media controls
 * (MPRIS): what's playing goes out, play/pause/next/… come in.
 */
private fun connectPlayback(container: AppContainer, mpris: Mpris?, host: WindowHost) {
    val queue = container.queue
    container.mainScope.launch {
        // The saved queue comes back (paused) once a login is known, then your other devices are
        // asked. Signing in again (after signing out) starts sharing afresh.
        container.session.state.map { it is SessionState.LoggedIn }.distinctUntilChanged().collect { signedIn ->
            if (signedIn) queue.start()
        }
    }
    if (mpris == null) return
    val main = container.mainScope
    mpris.controls = object : MprisControls {
        override fun raise() = host.raise()
        override fun quit() = host.quit()
        override fun play() { main.launch { if (signedIn(container)) queue.play() } }
        override fun pause() { main.launch { queue.pause() } }
        override fun playPause() { main.launch { if (signedIn(container)) queue.togglePlayPause() } }
        override fun next() { main.launch { queue.skipToNext() } }
        override fun previous() { main.launch { queue.skipToPrevious() } }
        override fun seekTo(positionMs: Long) { main.launch { queue.seekTo(positionMs) } }
        override fun setShuffle(enabled: Boolean) { main.launch { queue.setShuffle(enabled) } }
        override fun state() = queue.state.value
    }
    // Off the main thread: announcing goes through D-Bus.
    CoroutineScope(SupervisorJob() + Dispatchers.IO).launch {
        launch { queue.state.collect { mpris.update(it) } }
        queue.state.map { it.nowPlaying }.distinctUntilChanged().collectLatest { song ->
            val cover = song?.coverArtId?.let { container.coverFiles.file(it) }
            if (song != null) mpris.setCover(song.songId, cover?.path)
        }
    }
}

private fun signedIn(container: AppContainer) = container.session.state.value is SessionState.LoggedIn

/**
 * Opens and closes the window. The process can outlive its window (music keeps playing with
 * the window closed, step D3), so each window is its own short Compose application, and
 * between windows the main thread just waits to be asked for one again.
 */
private class WindowHost(private val ready: java.util.concurrent.CompletableFuture<AppContainer>) {
    /** The app's parts (built in the background at start; waits for them if needed). */
    private val container: AppContainer get() = ready.join()

    /** The desktop media controls, once Zotify's D-Bus name is claimed (null without a bus). */
    @Volatile var mpris: Mpris? = null

    private enum class Request { Raise, Quit }

    private val requests = Channel<Request>(Channel.UNLIMITED)
    @Volatile private var window: ComposeWindow? = null
    @Volatile private var quitting = false

    fun run() {
        while (!quitting) {
            showWindow()
            if (quitting || !keepRunningWithoutWindow()) break
            // The window's memory is garbage now: collect it, so the heap (and Zotify) shrinks
            // back while the music plays on its own.
            System.gc()
            // The window's native memory (drawing, covers) is freed too, but kept by the C
            // allocator for reuse unless asked to give it back.
            runCatching { LibC.instance.malloc_trim(0) }
            // Window closed: Zotify waits, drawing nothing and using no CPU, until the window is
            // wanted again (it then opens in a fraction of a second) or you quit.
            val request = runBlocking { requests.receive() }
            if (request == Request.Quit) break
        }
        try {
            shutDown()
        } finally {
            mpris?.close()
        }
        exitNow()
    }

    /**
     * Closing the window keeps Zotify running in the background (no frames, no CPU), so opening
     * it again takes a fraction of a second instead of a cold start (~1.8 s, mostly the graphics
     * driver). Quit (Ctrl+Q, or the account menu) ends it. Signed out, there's nothing to keep.
     */
    private fun keepRunningWithoutWindow() = signedIn(container)

    /** Saves the queue, tells your other devices where you stopped, and stops the audio. */
    private fun shutDown() {
        // Never more than a few seconds, whatever the server or mpv do.
        runBlocking {
            withTimeoutOrNull(SHUT_DOWN_MS) { shutDownSteps() }
        }
    }


    private suspend fun shutDownSteps() {
        withContext(Dispatchers.Main) {
            container.queue.pause()
            container.queue.saveNow()
        }
        container.sync.finish()
        withContext(Dispatchers.Main) { container.engine.release() }
    }

    private fun showWindow() = application(exitProcessOnExit = false) {
        Window(
            onCloseRequest = ::exitApplication,
            state = rememberWindowState(size = DpSize(1280.dp, 820.dp), position = WindowPosition(Alignment.Center)),
            title = "Zotify",
            icon = painterResource("icon.png"),
            onPreviewKeyEvent = { event ->
                if (event.type == KeyEventType.KeyDown && event.isCtrlPressed && event.key == Key.Q) {
                    quit()
                    true
                } else {
                    Shortcuts.preview?.invoke(event) ?: false
                }
            },
            onKeyEvent = { event -> Shortcuts.key?.invoke(event) ?: false },
        ) {
            // Until the app's parts are ready (only right after start), the window shows its
            // plain background.
            val loaded by androidx.compose.runtime.produceState(ready.getNow(null)) {
                if (value == null) value = withContext(Dispatchers.IO) { ready.join() }
            }
            val container = loaded
            if (container == null) {
                androidx.compose.foundation.layout.Box(
                    androidx.compose.ui.Modifier.fillMaxSize().background(com.madhava.zotify.ui.theme.ZColors.Black),
                )
                return@Window
            }
            DisposableEffect(window) {
                window.minimumSize = Dimension(MIN_WIDTH, MIN_HEIGHT)
                this@WindowHost.window = window
                // While the window is open, Zotify follows what your other devices play, live.
                container.sync.setWatched(true)
                onDispose {
                    container.sync.setWatched(false)
                    this@WindowHost.window = null
                    // Closing the window saves where you are and shares it with your other devices.
                    container.queue.save()
                }
            }
            // Coming back to Zotify: catch up with your other devices (e.g. music paused on the phone).
            val focused = LocalWindowInfo.current.isWindowFocused
            LaunchedEffect(focused) {
                if (focused && signedIn(container)) {
                    container.queue.pullFromOtherDevices()
                    // Hearts that couldn't load (e.g. started offline) come back now.
                    container.favorites.refreshIfNeeded()
                }
            }
            ZotifyTheme {
                ZotifyRoot(container, onQuit = ::quit)
            }
        }
    }

    /** Shows the window: brings it forward if it's open, or opens a new one. */
    fun raise() {
        val current = window
        if (current == null) {
            requests.trySend(Request.Raise)
            return
        }
        SwingUtilities.invokeLater {
            if (current.isMinimized) current.isMinimized = false
            current.toFront()
            current.requestFocus()
            focusOnHyprland()
        }
    }

    fun quit() {
        quitting = true
        val current = window
        if (current == null) {
            requests.trySend(Request.Quit)
        } else {
            SwingUtilities.invokeLater { current.dispatchEvent(WindowEvent(current, WindowEvent.WINDOW_CLOSING)) }
        }
    }

    private companion object {
        const val MIN_WIDTH = 720
        const val MIN_HEIGHT = 520
        const val SHUT_DOWN_MS = 6_000L
    }
}

/**
 * Ends the process at once, once everything is saved. Not [exitProcess]: the C library's exit
 * handlers then run, and the NVIDIA GL driver's one waits for the X display lock, which an AWT
 * thread may hold while the JVM has already stopped it: Zotify then never ends (seen
 * 2026-12-06, about one quit in three, as a stray copy that kept running).
 */
private fun exitNow(): Nothing {
    System.out.flush()
    System.err.flush()
    runCatching { LibC.instance._exit(0) }
    exitProcess(0) // Only if libc couldn't be reached.
}

/**
 * Hyprland ignores windows asking for focus by default, so a second launch (or a click in the
 * media controls) asks Hyprland itself to focus Zotify.
 */
private fun focusOnHyprland() {
    if (System.getenv("HYPRLAND_INSTANCE_SIGNATURE") == null) return
    Thread({
        // Hyprland with a Lua config (0.57+) takes Lua dispatchers; older ones the classic form.
        val worked = hyprctl("dispatch", "hl.dsp.focus({ window = \"class:^(zotify)$\" })") ||
            hyprctl("dispatch", "focuswindow", "class:^(zotify)$")
        if (!worked) println("Couldn't ask Hyprland to show the window")
    }, "hyprland-focus").apply { isDaemon = true }.start()
}

/** Runs hyprctl; true if Hyprland answered "ok". */
private fun hyprctl(vararg args: String): Boolean = try {
    val process = ProcessBuilder("hyprctl", *args).redirectErrorStream(true).start()
    val answer = process.inputStream.bufferedReader().readText().trim()
    process.waitFor(2, java.util.concurrent.TimeUnit.SECONDS)
    answer == "ok"
} catch (e: Exception) {
    false // No hyprctl: the window just stays where it is.
}

/**
 * The window's class name ("zotify"), which window managers and launchers use to match the
 * window with its .desktop entry and icon. Java otherwise names it after the main class.
 */
private fun useWindowClass(name: String) {
    try {
        val toolkit = Toolkit.getDefaultToolkit()
        toolkit.javaClass.getDeclaredField("awtAppClassName").apply { isAccessible = true }.set(toolkit, name)
    } catch (e: Exception) {
        // Not on X11 (or Java changed): the window keeps Java's default class name.
    }
}
