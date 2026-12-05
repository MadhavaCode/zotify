package com.madhava.zotify.ui.theme

import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween

/**
 * The app's motion, in one place so everything moves alike.
 *
 * - Things that travel (pages, sheets, cards) use springs: they start at once, ease in
 *   naturally, and a new touch mid-way carries on from where they are rather than jumping.
 * - Fades use the emphasized curves: in quickly and settle slowly; out quickly.
 * - Presses go in fast and firm, and come back with a little give.
 */
object Motion {
    /** Material's emphasized curve: a fast start that settles gently. */
    val Emphasized = CubicBezierEasing(0.2f, 0f, 0f, 1f)

    /** For things arriving: most of the way at once, then a long soft landing. */
    val EmphasizedDecelerate = CubicBezierEasing(0.05f, 0.7f, 0.1f, 1f)

    /** For things leaving: slow to go, then gone. */
    val EmphasizedAccelerate = CubicBezierEasing(0.3f, 0f, 0.8f, 0.15f)

    /** Moving into place with no bounce: pages, rows, panels. */
    fun <T> settle(visibilityThreshold: T? = null): FiniteAnimationSpec<T> =
        spring(dampingRatio = 1f, stiffness = 420f, visibilityThreshold = visibilityThreshold)

    /** Arriving with a touch of overshoot: cards, toasts, things that pop. */
    fun <T> pop(visibilityThreshold: T? = null): FiniteAnimationSpec<T> =
        spring(dampingRatio = 0.78f, stiffness = 520f, visibilityThreshold = visibilityThreshold)

    /** A quick, firm move: a press going in. */
    fun <T> snappy(visibilityThreshold: T? = null): FiniteAnimationSpec<T> =
        spring(dampingRatio = 1f, stiffness = Spring.StiffnessHigh, visibilityThreshold = visibilityThreshold)

    /** Coming back from a press: a little give. */
    fun <T> release(visibilityThreshold: T? = null): FiniteAnimationSpec<T> =
        spring(dampingRatio = 0.55f, stiffness = 600f, visibilityThreshold = visibilityThreshold)

    /** Fading in: quick to show, landing gently (but without a long dim tail). */
    fun <T> fadeIn(durationMillis: Int = 240, delayMillis: Int = 0): FiniteAnimationSpec<T> =
        tween(durationMillis, delayMillis, LinearOutSlowInEasing)

    /** Pages sliding across the whole screen: quick to go, no bounce. */
    fun <T> page(visibilityThreshold: T? = null): FiniteAnimationSpec<T> =
        spring(dampingRatio = 1f, stiffness = 480f, visibilityThreshold = visibilityThreshold)

    /** Fading out: gone fast, so the next thing has the stage. */
    fun <T> fadeOut(durationMillis: Int = 150): FiniteAnimationSpec<T> =
        tween(durationMillis, easing = EmphasizedAccelerate)
}
