package com.madhava.zotify.ui.theme

import androidx.compose.ui.graphics.Color

/** Zotify's palette: near-black base, a few lifted surfaces, and white text in three strengths. */
object ZColors {
    val Black = Color(0xFF08080A)
    val Surface1 = Color(0xFF101013)
    val Surface2 = Color(0xFF17171B)
    val Surface3 = Color(0xFF212127)
    val Hairline = Color(0x17FFFFFF)

    val TextPrimary = Color(0xFFF5F5F7)
    val TextSecondary = Color(0xFF9D9DA6)
    val TextTertiary = Color(0xFF63636C)

    val Error = Color(0xFFFF7A7A)

    /** Accent when nothing is playing; matches the app icon. */
    val DefaultAccent = Color(0xFFA9B6FF)

    /** The pure black behind the app icon. */
    val IconBlack = Color(0xFF000000)

    /** Accent for black-and-white album art. */
    val NeutralAccent = Color(0xFFD4D4DC)
}
