package com.madhava.zotify.ui.home

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.setValue
import androidx.compose.runtime.getValue
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.madhava.zotify.R
import com.madhava.zotify.ui.components.pressable
import com.madhava.zotify.ui.theme.ZColors

/** Your initial in a circle, beside Home's title: tap for who's signed in, and sign out. */
@Composable
fun AccountButton(username: String, server: String, onSignOut: () -> Unit) {
    var menuOpen by remember { mutableStateOf(false) }
    Box {
            Box(
                modifier = Modifier
                    .size(40.dp)
                    .pressable(onClick = { menuOpen = true }, pressedScale = 0.9f)
                    .clip(CircleShape)
                    .background(ZColors.Surface2)
                    .border(1.dp, ZColors.Hairline, CircleShape),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = username.take(1).uppercase().ifEmpty { "?" },
                    style = MaterialTheme.typography.labelLarge,
                    color = ZColors.TextPrimary,
                )
            }
            DropdownMenu(
                expanded = menuOpen,
                onDismissRequest = { menuOpen = false },
                shape = RoundedCornerShape(18.dp),
                containerColor = ZColors.Surface2,
                border = androidx.compose.foundation.BorderStroke(1.dp, ZColors.Hairline),
            ) {
                Column(Modifier.padding(horizontal = 16.dp, vertical = 10.dp)) {
                    Text(
                        username,
                        style = MaterialTheme.typography.titleSmall,
                        color = ZColors.TextPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Spacer(Modifier.height(2.dp))
                    Text(
                        server,
                        style = MaterialTheme.typography.bodySmall,
                        color = ZColors.TextSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                HorizontalDivider(color = ZColors.Hairline, modifier = Modifier.padding(vertical = 4.dp))
                DropdownMenuItem(
                    text = { Text("Sign out", style = MaterialTheme.typography.bodyLarge) },
                    leadingIcon = {
                        Icon(painterResource(R.drawable.ic_logout), contentDescription = null, modifier = Modifier.size(20.dp))
                    },
                    onClick = {
                        menuOpen = false
                        onSignOut()
                    },
                )
            }
    }
}
