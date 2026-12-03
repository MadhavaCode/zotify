package com.madhava.zotify.playback

import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.source.ShuffleOrder
import androidx.media3.exoplayer.source.ShuffleOrder.DefaultShuffleOrder
import java.security.SecureRandom

/**
 * The order songs play in when shuffle is on.
 *
 * Uses a Fisher–Yates shuffle driven by [SecureRandom] (the system's cryptographic random
 * source), so every order of the queue is equally likely and nothing about it is predictable.
 * Each song plays once before any song repeats. The song you start from always plays first,
 * and every other song in the queue comes after it in random order. Songs added later
 * line up after the ones already waiting.
 */
@OptIn(UnstableApi::class)
class SecureShuffleOrder private constructor(private val order: ShuffleOrder) : ShuffleOrder {

    override fun getLength(): Int = order.length
    override fun getNextIndex(index: Int): Int = order.getNextIndex(index)
    override fun getPreviousIndex(index: Int): Int = order.getPreviousIndex(index)
    override fun getLastIndex(): Int = order.lastIndex
    override fun getFirstIndex(): Int = order.firstIndex

    /** A new queue was set: shuffle all of it, starting from [startIndex]. */
    override fun cloneAndSet(insertionCount: Int, startIndex: Int): ShuffleOrder =
        create(insertionCount, startIndex)

    /**
     * Songs added to the queue (more songs fetched while you listen) play after everything
     * already lined up, in random order among themselves. The existing order is kept.
     */
    override fun cloneAndInsert(insertionIndex: Int, insertionCount: Int): ShuffleOrder {
        val indices = IntArray(order.length + insertionCount)
        var position = 0
        var index = order.firstIndex
        while (index != C.INDEX_UNSET) {
            indices[position++] = if (index >= insertionIndex) index + insertionCount else index
            index = order.getNextIndex(index)
        }
        val added = IntArray(insertionCount) { insertionIndex + it }
        shuffle(added, from = 0)
        added.copyInto(indices, destinationOffset = position)
        return SecureShuffleOrder(DefaultShuffleOrder(indices, random.nextLong()))
    }

    // Removing or moving songs keeps the existing order.
    override fun cloneAndRemove(indexFrom: Int, indexToExclusive: Int): ShuffleOrder =
        SecureShuffleOrder(order.cloneAndRemove(indexFrom, indexToExclusive))

    override fun cloneAndMove(indexFrom: Int, indexToExclusive: Int, newIndexFrom: Int): ShuffleOrder =
        SecureShuffleOrder(order.cloneAndMove(indexFrom, indexToExclusive, newIndexFrom))

    override fun cloneAndClear(): ShuffleOrder = create(0)

    companion object {
        private val random = SecureRandom()

        /** A fresh random order of [length] songs. [startIndex], if given, plays first. */
        fun create(length: Int, startIndex: Int = C.INDEX_UNSET): SecureShuffleOrder {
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
            return SecureShuffleOrder(DefaultShuffleOrder(indices, random.nextLong()))
        }

        /** Exactly this order (a list of queue indices, each once). Used to put a song back in place for "previous". */
        fun of(order: IntArray): SecureShuffleOrder = SecureShuffleOrder(DefaultShuffleOrder(order, random.nextLong()))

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
}
