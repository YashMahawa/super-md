package dev.supermd.studio

import dev.agichaos.reze.R

import android.provider.Settings
import androidx.compose.animation.core.AnimationSpec
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.stateDescription

internal data class OutlineRow(val heading:OutlineHeading,val depth:Int,val children:Boolean,val collapsible:Boolean)
private fun singleOutlineRootId(entries:List<OutlineHeading>):String? {
    val levels=mutableListOf<Int>()
    var rootId:String?=null
    var roots=0
    entries.forEach { heading->
        while(levels.isNotEmpty() && levels.last()>=heading.level)levels.removeAt(levels.lastIndex)
        if(levels.isEmpty()) { roots++;rootId=heading.id }
        levels.add(heading.level)
    }
    return rootId.takeIf{roots==1}
}
internal fun outlineRows(entries:List<OutlineHeading>,expanded:Set<String>):List<OutlineRow> {
    val singleRootId=singleOutlineRootId(entries)
    val parents=mutableListOf<Pair<OutlineHeading,Boolean>>()
    return buildList {entries.forEachIndexed {index,heading->
        while(parents.isNotEmpty() && parents.last().first.level>=heading.level)parents.removeAt(parents.lastIndex)
        val visible=parents.all{it.second}
        val children=entries.getOrNull(index+1)?.let{it.level>heading.level}?:false
        if(visible)add(OutlineRow(heading,parents.size,children,children && heading.id!=singleRootId))
        parents.add(heading to (visible && (heading.id in expanded || heading.id==singleRootId)))
    }}
}
internal fun outlineChevronAnimationSpec(motion:Boolean):AnimationSpec<Float> = if(motion)tween(150) else snap()
@Composable internal fun OutlinePanel(
    entries:List<OutlineHeading>,
    noteId:String,
    modifier:Modifier=Modifier,
    motion:Boolean=Settings.Global.getFloat(LocalContext.current.contentResolver,Settings.Global.ANIMATOR_DURATION_SCALE,1f)!=0f,
    navigate:(OutlineHeading)->Unit,
) {
    var expanded by remember(noteId){mutableStateOf(emptySet<String>())}
    val rows=remember(entries,expanded){outlineRows(entries,expanded)}
    if(entries.isEmpty())Text(stringResource(R.string.outline_empty),modifier.padding(16.dp),color=MaterialTheme.colorScheme.onSurfaceVariant)
    else LazyColumn(modifier.fillMaxWidth().heightIn(max=520.dp),verticalArrangement=Arrangement.spacedBy(2.dp)) {
        items(rows,key={it.heading.id}) {row->
            val open=row.heading.id in expanded
            val toggle={expanded=if(open)expanded-row.heading.id else expanded+row.heading.id}
            val chevron by animateFloatAsState(
                targetValue=if(open)0f else -90f,
                animationSpec=outlineChevronAnimationSpec(motion),
                label="Outline chevron",
            )
            // Keep chevron expand/collapse and heading navigation as disjoint >=48dp siblings.
            Row(
                Modifier.fillMaxWidth().padding(start=(minOf(row.depth,5)*16).dp,end=8.dp).heightIn(min=48.dp),
                verticalAlignment=Alignment.CenterVertically,
            ) {
                if(row.depth>0)Box(Modifier.padding(end=4.dp).width(2.dp).height(18.dp).clip(RoundedCornerShape(1.dp)).background(MaterialTheme.colorScheme.outlineVariant))
                if(row.collapsible) {
                    IconButton(onClick=toggle,modifier=Modifier.size(48.dp)) {
                        Icon(
                            Icons.Rounded.ExpandMore,
                            stringResource(if(open)R.string.collapse_item else R.string.expand_item, row.heading.title),
                            Modifier.size(22.dp).rotate(chevron),
                            tint=MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                } else Spacer(Modifier.size(48.dp))
                val levelLabel=stringResource(R.string.heading_level,row.heading.level)
                Surface(
                    onClick={navigate(row.heading)},
                    shape=RoundedCornerShape(50),
                    color=Color.Transparent,
                    modifier=Modifier.weight(1f).sizeIn(minWidth=48.dp,minHeight=48.dp).semantics{stateDescription=levelLabel},
                ) {
                    Box(
                        Modifier.fillMaxWidth().heightIn(min=48.dp).padding(horizontal=8.dp,vertical=6.dp),
                        contentAlignment=Alignment.CenterStart,
                    ) {
                        Text(
                            row.heading.title,
                            maxLines=2,
                            overflow=TextOverflow.Ellipsis,
                            style=if(row.depth==0)MaterialTheme.typography.titleSmall else MaterialTheme.typography.bodyMedium,
                            color=if(row.depth==0)MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        }
    }
}
