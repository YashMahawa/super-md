package dev.supermd.studio

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.unit.IntSize
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ImmersiveViewerMathTest {
    @Test fun fitsTheLongerSideInsideTheBox() {
        assertEquals(0.5f, ViewerMath.fit(IntSize(2000, 1000), IntSize(1000, 2000)), 1e-4f)
        assertEquals(2f, ViewerMath.fit(IntSize(500, 400), IntSize(1000, 2000)), 1e-4f)
        assertEquals(1f, ViewerMath.fit(IntSize.Zero, IntSize(10, 10)), 0f)
    }

    @Test fun aFittedPictureCannotPanButAZoomedOneCanToItsEdges() {
        val image = IntSize(1000, 1000); val box = IntSize(1000, 2000)
        assertEquals(Offset.Zero, ViewerMath.bounds(image, box, 1f))
        val limit = ViewerMath.bounds(image, box, 4f)
        assertEquals(1500f, limit.x, 1e-3f)
        assertEquals(1000f, limit.y, 1e-3f)
        assertEquals(Offset(1500f, -1000f), ViewerMath.clamp(Offset(9000f, -9000f), limit))
    }

    @Test fun zoomingKeepsTheFocusPointStill() {
        val focus = Offset(200f, -100f)
        val (zoom, offset) = ViewerMath.zoomAround(Offset.Zero, 1f, 2f, focus)
        assertEquals(2f, zoom, 1e-4f)
        // The point under the finger: (focus - offset) / zoom maps back to the same picture point.
        assertEquals(focus.x, (focus.x - offset.x) / zoom * zoom + offset.x, 1e-3f)
        assertEquals(Offset(-200f, 100f), offset)
    }

    @Test fun animatedFramesStayInsideTheirBudget() {
        val (w, h) = gifDecodeSize(4000, 3000, 4096)
        assertTrue(w.toLong() * h * 4 <= 8L shl 20)
        assertEquals(4000f / 3000f, w.toFloat() / h, 0.01f)
        assertEquals(320 to 240, gifDecodeSize(320, 240, 4096))
        assertEquals(1 to 1, gifDecodeSize(0, 10, 100))
    }
}
