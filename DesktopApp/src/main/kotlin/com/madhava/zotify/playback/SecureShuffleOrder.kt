package com.madhava.zotify.playback

import java.security.SecureRandom

/**
 * The order songs play in when shuffle is on, as a list of queue indices.
 *
 * Uses a Fisher–Yates shuffle driven by [SecureRandom] (the system's cryptographic random
 * source), so every order of the queue is equally likely and nothing about it is predictable.
 * Each song plays once before any song repeats. The song you start from always plays first,
 * and every other song in the queue comes after it in random order. Songs added later
 * line up after the ones already waiting. (The same rules as the phone's.)
 */
object SecureShuffleOrder {
    private val random = SecureRandom()

    /** A fresh random order of [length] songs. [startIndex], if given, plays first. */
    fun create(length: Int, startIndex: Int = -1): IntArray {
        val indices = IntArray(length) { it }
        // Pin the starting song to the front, then shuffle everything after it.
        val first = if (startIndex in 0 until length) {
            indices[startIndex] = 0
            indices[0] = startIndex
            1
        } else {
            0
        }
        shuffle(indices, from = first)
        return indices
    }

    /** [order] with [count] songs added at the end of the queue (from index [from]), in random order after the rest. */
    fun withAdded(order: IntArray, from: Int, count: Int): IntArray {
        val added = IntArray(count) { from + it }
        shuffle(added, from = 0)
        return order + added
    }

    /** A random index in 0 until [size], or 0 for an empty list. */
    fun randomIndex(size: Int): Int = if (size > 0) random.nextInt(size) else 0

    /** Fisher–Yates over values[from until size]. */
    private fun shuffle(values: IntArray, from: Int) {
        for (i in values.size - 1 downTo from + 1) {
            val j = from + random.nextInt(i - from + 1)
            val swap = values[i]
            values[i] = values[j]
            values[j] = swap
        }
    }
}
