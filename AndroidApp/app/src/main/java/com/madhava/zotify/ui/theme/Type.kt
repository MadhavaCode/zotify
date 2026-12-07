package com.madhava.zotify.ui.theme

import androidx.compose.material3.Typography
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontVariation
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import com.madhava.zotify.R

/** Geist (variable font) in the weights we use. */
val Geist = FontFamily(
    geist(FontWeight.Normal),
    geist(FontWeight.Medium),
    geist(FontWeight.SemiBold),
    geist(FontWeight.Bold),
    geist(FontWeight.ExtraBold),
)

private fun geist(weight: FontWeight) = Font(
    resId = R.font.geist,
    weight = weight,
    variationSettings = FontVariation.Settings(FontVariation.weight(weight.weight)),
)

private fun style(size: Int, line: Int, weight: FontWeight, tracking: Double = 0.0) = TextStyle(
    fontFamily = Geist,
    fontSize = size.sp,
    lineHeight = line.sp,
    fontWeight = weight,
    letterSpacing = tracking.em,
)

val ZotifyTypography = Typography(
    displayLarge = style(46, 50, FontWeight.Bold, -0.045),
    displayMedium = style(38, 44, FontWeight.Bold, -0.04),
    displaySmall = style(34, 40, FontWeight.Bold, -0.035),
    headlineLarge = style(28, 34, FontWeight.Bold, -0.03),
    headlineMedium = style(24, 30, FontWeight.SemiBold, -0.025),
    headlineSmall = style(21, 28, FontWeight.SemiBold, -0.02),
    titleLarge = style(19, 26, FontWeight.SemiBold, -0.015),
    titleMedium = style(16, 22, FontWeight.Medium, -0.01),
    titleSmall = style(15, 20, FontWeight.Medium, -0.005),
    bodyLarge = style(16, 24, FontWeight.Normal, -0.005),
    bodyMedium = style(14, 20, FontWeight.Normal),
    bodySmall = style(13, 18, FontWeight.Normal),
    labelLarge = style(15, 20, FontWeight.SemiBold, -0.005),
    labelMedium = style(13, 16, FontWeight.Medium),
    labelSmall = style(11, 14, FontWeight.Medium, 0.04),
)

/** Durations line up when digits are all the same width. */
val TabularNumbers = TextStyle(fontFeatureSettings = "tnum")
