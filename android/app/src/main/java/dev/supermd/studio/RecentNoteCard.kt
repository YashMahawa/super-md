package dev.supermd.studio

import dev.agichaos.reze.R

import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.material.icons.rounded.Close
import androidx.compose.ui.res.stringResource

@Composable internal fun RecentNoteCard(note:RecentNote,selected:Boolean,onOpen:()->Unit,onPin:()->Unit,onRemove:(()->Unit)?=null) {
    var menu by remember(note.uri) { mutableStateOf(false) }
    val colors=MaterialTheme.colorScheme
    val pinnedLabel=stringResource(R.string.pinned)
    val actionsLabel=stringResource(R.string.recent_note_actions)
    Box {
        Surface(shape=RoundedCornerShape(16.dp),color=if(selected)colors.secondaryContainer else colors.surfaceContainerLow,contentColor=if(selected)colors.onSecondaryContainer else colors.onSurface,
            modifier=Modifier.fillMaxWidth().semantics { if(note.pinned)stateDescription=pinnedLabel }.combinedClickable(onClick=onOpen,onLongClickLabel=actionsLabel,onLongClick={menu=true})) {
            Row(Modifier.fillMaxWidth().heightIn(min=48.dp).padding(start=14.dp,end=if(onRemove!=null)4.dp else 14.dp,top=if(onRemove!=null)4.dp else 14.dp,bottom=if(onRemove!=null)4.dp else 14.dp),verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(12.dp)) {
                Icon(painterResource(R.drawable.symbol_file),null,Modifier.size(24.dp))
                Text(note.name,Modifier.weight(1f),maxLines=2,overflow=TextOverflow.Ellipsis,style=MaterialTheme.typography.bodyMedium)
                if(note.pinned)Icon(painterResource(R.drawable.symbol_pin_light),null,Modifier.size(16.dp),tint=colors.onSurfaceVariant)
                if(onRemove!=null)IconButton(onClick=onRemove,modifier=Modifier.size(44.dp)) {
                    Icon(androidx.compose.material.icons.Icons.Rounded.Close,stringResource(R.string.remove_from_recent_named,note.name),Modifier.size(18.dp),tint=colors.onSurfaceVariant)
                }
            }
        }
        DropdownMenu(expanded=menu,onDismissRequest={menu=false}) {
            DropdownMenuItem(text={Text(stringResource(if(note.pinned)R.string.unpin_note else R.string.pin_note))},onClick={menu=false;onPin()})
            if(onRemove!=null)DropdownMenuItem(text={Text(stringResource(R.string.remove_from_recent))},onClick={menu=false;onRemove()})
        }
    }
}
