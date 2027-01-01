package com.xyzterm.terminal.blood

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Typeface
import android.text.InputType
import android.util.AttributeSet
import android.util.TypedValue
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import kotlin.math.max

/**
 * Experimental Android terminal view backed by [BloodTerminalEmulator].
 *
 * This renders the Blood VT viewport as a monospace cell grid and forwards key/IME input either to [onInput] (for a
 * PTY/session) or directly into the emulator.
 */
class BloodTerminalView
@JvmOverloads
constructor(
    context: Context,
    attrs: AttributeSet? = null,
    defStyleAttr: Int = 0,
) : View(context, attrs, defStyleAttr) {
    private val emulator = BloodTerminalEmulator()

    private val textPaint =
        Paint(Paint.ANTI_ALIAS_FLAG).apply {
            typeface = Typeface.MONOSPACE
            color = Color.rgb(230, 225, 216)
        }

    private val cursorPaint =
        Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.rgb(212, 171, 136)
            alpha = 0x80
        }

    private var backgroundColor = Color.rgb(26, 24, 22)
    private var cellWidth = 1f
    private var cellHeight = 1f
    private var textSizeSp = 14f

    /** Optional PTY/session sink. When null, input is fed straight into the emulator. */
    var onInput: ((ByteArray) -> Unit)? = null

    val terminalEmulator: BloodTerminalEmulator
        get() = emulator

    init {
        setBackgroundColor(backgroundColor)
        isFocusable = true
        isFocusableInTouchMode = true
        importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO
        applyTextSize()
    }

    fun setTerminalTextSize(sp: Float) {
        textSizeSp = sp.coerceAtLeast(4f)
        applyTextSize()
        requestLayout()
        invalidate()
    }

    fun setTerminalColors(
        foreground: Int,
        background: Int,
        cursor: Int,
    ) {
        textPaint.color = foreground
        backgroundColor = background
        cursorPaint.color = cursor
        setBackgroundColor(background)
        invalidate()
    }

    fun feed(bytes: ByteArray) {
        emulator.feed(bytes)
        invalidate()
    }

    fun release() {
        emulator.close()
    }

    override fun onCheckIsTextEditor(): Boolean = true

    override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection {
        outAttrs.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        outAttrs.imeOptions =
            EditorInfo.IME_ACTION_NONE or EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_FLAG_NO_FULLSCREEN
        return object : BaseInputConnection(this, false) {
            override fun commitText(
                text: CharSequence?,
                newCursorPosition: Int,
            ): Boolean {
                if (text != null && text.isNotEmpty()) {
                    sendInput(text.toString().toByteArray(Charsets.UTF_8))
                }
                return true
            }

            override fun deleteSurroundingText(
                beforeLength: Int,
                afterLength: Int,
            ): Boolean {
                val count = max(beforeLength, afterLength)
                if (count > 0) {
                    sendInput(ByteArray(count) { 0x7f.toByte() })
                }
                return true
            }

            override fun sendKeyEvent(event: KeyEvent): Boolean {
                if (event.action == KeyEvent.ACTION_DOWN) {
                    return this@BloodTerminalView.onKeyDown(event.keyCode, event)
                }
                return true
            }
        }
    }

    override fun onKeyDown(
        keyCode: Int,
        event: KeyEvent,
    ): Boolean {
        val bytes =
            when (keyCode) {
                KeyEvent.KEYCODE_ENTER,
                KeyEvent.KEYCODE_NUMPAD_ENTER -> "\r".toByteArray(Charsets.UTF_8)

                KeyEvent.KEYCODE_DEL -> byteArrayOf(0x7f.toByte())
                KeyEvent.KEYCODE_FORWARD_DEL -> "\u001b[3~".toByteArray(Charsets.UTF_8)
                KeyEvent.KEYCODE_TAB -> "\t".toByteArray(Charsets.UTF_8)
                KeyEvent.KEYCODE_ESCAPE -> byteArrayOf(0x1b.toByte())
                KeyEvent.KEYCODE_DPAD_UP -> "\u001b[A".toByteArray(Charsets.UTF_8)
                KeyEvent.KEYCODE_DPAD_DOWN -> "\u001b[B".toByteArray(Charsets.UTF_8)
                KeyEvent.KEYCODE_DPAD_RIGHT -> "\u001b[C".toByteArray(Charsets.UTF_8)
                KeyEvent.KEYCODE_DPAD_LEFT -> "\u001b[D".toByteArray(Charsets.UTF_8)
                KeyEvent.KEYCODE_MOVE_HOME -> "\u001b[H".toByteArray(Charsets.UTF_8)
                KeyEvent.KEYCODE_MOVE_END -> "\u001b[F".toByteArray(Charsets.UTF_8)
                KeyEvent.KEYCODE_PAGE_UP -> "\u001b[5~".toByteArray(Charsets.UTF_8)
                KeyEvent.KEYCODE_PAGE_DOWN -> "\u001b[6~".toByteArray(Charsets.UTF_8)
                else -> {
                    val unicode = event.unicodeChar
                    if (unicode == 0) return super.onKeyDown(keyCode, event)
                    val code = if (event.isCtrlPressed) unicode and 0x1f else unicode
                    String(Character.toChars(code)).toByteArray(Charsets.UTF_8)
                }
            }
        sendInput(bytes)
        return true
    }

    override fun onSizeChanged(
        w: Int,
        h: Int,
        oldw: Int,
        oldh: Int,
    ) {
        super.onSizeChanged(w, h, oldw, oldh)
        if (w <= 0 || h <= 0) return
        val rows = max(1, (h / cellHeight).toInt())
        val cols = max(1, (w / cellWidth).toInt())
        emulator.resize(rows, cols)
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        canvas.drawColor(backgroundColor)

        val left = paddingLeft.toFloat()
        val top = paddingTop.toFloat()
        val fontMetrics = textPaint.fontMetrics
        val rows = emulator.rows

        if (emulator.cursorVisible) {
            val cursorLeft = left + emulator.cursorCol * cellWidth
            val cursorTop = top + emulator.cursorRow * cellHeight
            canvas.drawRect(
                cursorLeft,
                cursorTop,
                cursorLeft + cellWidth,
                cursorTop + cellHeight,
                cursorPaint,
            )
        }

        for (row in 0 until rows) {
            val text = emulator.rowText(row)
            if (text.isEmpty()) continue
            val baseline = top + row * cellHeight - fontMetrics.ascent
            canvas.drawText(text, left, baseline, textPaint)
        }
    }

    private fun sendInput(bytes: ByteArray) {
        val sink = onInput
        if (sink != null) {
            sink(bytes)
        } else {
            emulator.feed(bytes)
            invalidate()
        }
    }

    private fun applyTextSize() {
        textPaint.textSize =
            TypedValue.applyDimension(
                TypedValue.COMPLEX_UNIT_SP,
                textSizeSp,
                resources.displayMetrics,
            )
        cellWidth = max(1f, textPaint.measureText("M"))
        val fontMetrics = textPaint.fontMetrics
        cellHeight = max(1f, fontMetrics.descent - fontMetrics.ascent)
    }
}
