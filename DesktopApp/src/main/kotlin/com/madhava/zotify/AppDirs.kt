package com.madhava.zotify

import java.io.File
import java.nio.file.Files
import java.nio.file.attribute.PosixFilePermissions

/**
 * Where Zotify keeps its files, following the XDG base directories:
 * settings and login in ~/.config/zotify-desktop, the queue in ~/.local/state/zotify-desktop,
 * covers in ~/.cache/zotify-desktop. Each folder is readable only by you.
 *
 * "zotify-desktop", not "zotify": the Zotify downloader (a different program) uses
 * ~/.config/zotify and the `zotify` command.
 */
object AppDirs {
    val config: File by lazy { private(xdg("XDG_CONFIG_HOME", ".config")) }
    val state: File by lazy { private(xdg("XDG_STATE_HOME", ".local/state")) }
    val cache: File by lazy { private(xdg("XDG_CACHE_HOME", ".cache")) }

    private fun xdg(variable: String, fallback: String): File {
        val base = System.getenv(variable)?.takeIf { it.startsWith("/") }
            ?: File(System.getProperty("user.home"), fallback).path
        return File(base, NAME)
    }

    const val NAME = "zotify-desktop"

    private fun private(dir: File): File {
        dir.mkdirs()
        runCatching { Files.setPosixFilePermissions(dir.toPath(), PosixFilePermissions.fromString("rwx------")) }
        return dir
    }

    /** Makes [file] readable and writable only by you (like an SSH key). */
    fun makePrivate(file: File) {
        runCatching { Files.setPosixFilePermissions(file.toPath(), PosixFilePermissions.fromString("rw-------")) }
    }
}
