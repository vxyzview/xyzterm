package com.xyzterm.terminal.blood

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Typeface
import android.text.InputType
import android.util.AttributeSet
import android.view.KeyEvent
import android.view.Menu
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.View
import android.view.ViewConfiguration
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import kotlin.math.abs
import kotlin.math.max

/**
 * Terminal view rendered from the Blood VT engine.
 *
 * It exposes the same shape the app's terminal screen expects from the previous Termux TerminalView: session
 * attachment, redraw events, font/color configuration, and key/IME input.
 */
class TerminalView
@JvmOverloads
constructor(
    context: Context,
    attrs: AttributeSet? = null,
    defStyleAttr: Int = 0,
) : View(context, attrs, defStyleAttr) {
    var mTermSession: TerminalSession? = null
    var mEmulator: TerminalEmulator? = null
    var mClient: TerminalViewClient? = null

    val currentSession: TerminalSession?
        get() = mTermSession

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
    private var textSizePx = 32f
    private var topRowOffset = 0
    private var downX = 0f
    private var downY = 0f
    private var lastY = 0f
    private var dragging = false

    private val touchSlop = ViewConfiguration.get(context).scaledTouchSlop

    private val scaleDetector =
        ScaleGestureDetector(
            context,
            object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
                override fun onScale(detector: ScaleGestureDetector): Boolean {
                    mClient?.onScale(detector.scaleFactor)
                    return true
                }
            },
        )

    init {
        setBackgroundColor(backgroundColor)
        isFocusable = true
        isFocusableInTouchMode = true
        importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO
        updateMetrics()
    }

    fun setTerminalViewClient(client: TerminalViewClient?) {
        mClient = client
    }

    fun attachSession(session: TerminalSession): Boolean {
        mTermSession = session
        mEmulator = session.emulator
        topRowOffset = 0
        updateSize()
        invalidate()
        mClient?.onEmulatorSet()
        return true
    }

    fun onScreenUpdated() {
        invalidate()
    }

    fun setTextSize(px: Int) {
        textSizePx = px.coerceAtLeast(4).toFloat()
        updateMetrics()
        updateSize()
        invalidate()
    }

    fun setTypeface(typeface: Typeface?) {
        textPaint.typeface = typeface ?: Typeface.MONOSPACE
        updateMetrics()
        updateSize()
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

    fun setTerminalCursorBlinkerState(
        start: Boolean,
        reset: Boolean,
    ) {
        if (start || reset) invalidate()
    }

    fun onContextMenuClosed(menu: Menu) {}

    fun getTopRow(): Int = topRowOffset

    fun setTopRow(row: Int) {
        val scrollback = mEmulator?.scrollbackLength?.coerceAtMost(Int.MAX_VALUE.toLong())?.toInt() ?: 0
        topRowOffset = row.coerceIn(-scrollback, 0)
        invalidate()
    }

    val selectedText: String?
        get() = null

    fun isSelectingText(): Boolean = false

    fun getColumnAndRow(
        e: MotionEvent,
        clamp: Boolean,
    ): IntArray {
        val cols = mEmulator?.cols ?: 0
        val rows = mEmulator?.rows ?: 0
        var col = ((e.x - paddingLeft) / cellWidth).toInt()
        var row = ((e.y - paddingTop) / cellHeight).toInt()
        if (clamp) {
            col = col.coerceIn(0, max(0, cols - 1))
            row = row.coerceIn(0, max(0, rows - 1))
        }
        return intArrayOf(col, row)
    }

    fun updateSize() {
        val emulator = mEmulator ?: return
        val width = width - paddingLeft - paddingRight
        val height = height - paddingTop - paddingBottom
        if (width <= 0 || height <= 0) return
        val rows = max(1, (height / cellHeight).toInt())
        val cols = max(1, (width / cellWidth).toInt())
        if (rows != emulator.rows || cols != emulator.cols) {
            mTermSession?.updateSize(rows, cols, cellWidth.toInt(), cellHeight.toInt())
        }
    }

    override fun onSizeChanged(
        w: Int,
        h: Int,
        oldw: Int,
        oldh: Int,
    ) {
        super.onSizeChanged(w, h, oldw, oldh)
        updateSize()
        invalidate()
    }

    override fun onCheckIsTextEditor(): Boolean = true

    override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection {
        outAttrs.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        outAttrs.imeOptions =
            EditorInfo.IME_ACTION_NONE or EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_FLAG_NO_FULLSCREEN
        return object : BaseInputConnection(this@TerminalView, false) {
            override fun commitText(
                text: CharSequence?,
                newCursorPosition: Int,
            ): Boolean {
                if (text != null && text.isNotEmpty()) {
                    writeText(text.toString())
                }
                return true
            }

            override fun deleteSurroundingText(
                beforeLength: Int,
                afterLength: Int,
            ): Boolean {
                val count = max(beforeLength, afterLength)
                if (count > 0) {
                    writeText("\u007f".repeat(count))
                }
                return true
            }

            override fun sendKeyEvent(event: KeyEvent): Boolean {
                if (event.action == KeyEvent.ACTION_DOWN) {
                    return this@TerminalView.onKeyDown(event.keyCode, event)
                }
                return true
            }
        }
    }

    override fun onKeyDown(
        keyCode: Int,
        event: KeyEvent,
    ): Boolean {
        val session = mTermSession ?: return super.onKeyDown(keyCode, event)
        if (mClient?.onKeyDown(keyCode, event, session) == true) return true

        val ctrl = event.isCtrlPressed || mClient?.readControlKey() == true
        val alt = event.isAltPressed || mClient?.readAltKey() == true
        val shift = event.isShiftPressed || mClient?.readShiftKey() == true

        val bytes = encodeKey(keyCode, event, ctrl, alt, shift)
        if (bytes != null) {
            session.write(bytes)
            return true
        }
        return super.onKeyDown(keyCode, event)
    }

    override fun onKeyUp(
        keyCode: Int,
        event: KeyEvent,
    ): Boolean {
        mClient?.onKeyUp(keyCode, event)
        return super.onKeyUp(keyCode, event)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        scaleDetector.onTouchEvent(event)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                downX = event.x
                downY = event.y
                lastY = event.y
                dragging = false
                return true
            }
            MotionEvent.ACTION_MOVE -> {
                if (!dragging) {
                    dragging = abs(event.x - downX) > touchSlop || abs(event.y - downY) > touchSlop
                }
                if (dragging) {
                    val delta = lastY - event.y
                    lastY = event.y
                    val lines = (delta / cellHeight).toInt()
                    if (lines != 0) {
                        val scrollback = mEmulator?.scrollbackLength?.coerceAtMost(Int.MAX_VALUE.toLong())?.toInt() ?: 0
                        topRowOffset = (topRowOffset + lines).coerceIn(-scrollback, 0)
                        invalidate()
                    }
                }
                return true
            }
            MotionEvent.ACTION_UP -> {
                if (!dragging) {
                    requestFocus()
                    performClick()
                    mClient?.onSingleTapUp(event)
                }
                dragging = false
                return true
            }
            MotionEvent.ACTION_CANCEL -> {
                dragging = false
                return true
            }
        }
        return super.onTouchEvent(event)
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        canvas.drawColor(backgroundColor)

        val emulator = mEmulator ?: return
        val left = paddingLeft.toFloat()
        val top = paddingTop.toFloat()
        val fontMetrics = textPaint.fontMetrics
        val scrollback = emulator.scrollbackLength.coerceAtMost(Int.MAX_VALUE.toLong()).toInt()
        val start = (scrollback + topRowOffset).coerceIn(0, scrollback)
        val rows = emulator.rows

        if (topRowOffset == 0 && emulator.cursorVisible) {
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
            val absolute = start + row
            val text =
                if (absolute < scrollback) {
                    emulator.scrollbackRowText(absolute)
                } else {
                    emulator.rowText(absolute - scrollback)
                }
            if (text.isEmpty()) continue
            val baseline = top + row * cellHeight - fontMetrics.ascent
            canvas.drawText(text, left, baseline, textPaint)
        }
    }

    override fun performClick(): Boolean = super.performClick()

    private fun writeText(text: String) {
        val session = mTermSession
        if (session != null) {
            session.write(text)
        } else {
            mEmulator?.feed(text)
            invalidate()
        }
    }

    private fun encodeKey(
        keyCode: Int,
        event: KeyEvent,
        ctrl: Boolean,
        alt: Boolean,
        shift: Boolean,
    ): String? {
        val modifier = 1 + (if (shift) 1 else 0) + (if (alt) 2 else 0) + (if (ctrl) 4 else 0)
        fun arrow(letter: Char): String = if (modifier == 1) "\u001b[$letter" else "\u001b[1;$modifier$letter"
        val base =
            when (keyCode) {
                KeyEvent.KEYCODE_ENTER,
                KeyEvent.KEYCODE_NUMPAD_ENTER -> "\r"
                KeyEvent.KEYCODE_DEL -> "\u007f"
                KeyEvent.KEYCODE_FORWARD_DEL -> "\u001b[3~"
                KeyEvent.KEYCODE_TAB -> if (shift && !ctrl && !alt) "\u001b[Z" else "\t"
                KeyEvent.KEYCODE_ESCAPE -> "\u001b"
                KeyEvent.KEYCODE_DPAD_UP -> arrow('A')
                KeyEvent.KEYCODE_DPAD_DOWN -> arrow('B')
                KeyEvent.KEYCODE_DPAD_RIGHT -> arrow('C')
                KeyEvent.KEYCODE_DPAD_LEFT -> arrow('D')
                KeyEvent.KEYCODE_MOVE_HOME -> "\u001b[H"
                KeyEvent.KEYCODE_MOVE_END -> "\u001b[F"
                KeyEvent.KEYCODE_PAGE_UP -> "\u001b[5~"
                KeyEvent.KEYCODE_PAGE_DOWN -> "\u001b[6~"
                KeyEvent.KEYCODE_INSERT -> "\u001b[2~"
                else -> null
            }
        if (base != null) return if (alt && keyCode != KeyEvent.KEYCODE_ESCAPE) "\u001b$base" else base

        val unicode = event.unicodeChar
        if (unicode == 0) return null
        val code =
            when {
                ctrl && unicode == ' '.code -> 0
                ctrl -> unicode.toChar().uppercaseChar().code and 0x1f
                else -> unicode
            }
        val text = String(Character.toChars(code))
        return if (alt) "\u001b$text" else text
    }

    private fun updateMetrics() {
        textPaint.textSize = textSizePx
        cellWidth = max(1f, textPaint.measureText("M"))
        val metrics = textPaint.fontMetrics
        cellHeight = max(1f, metrics.descent - metrics.ascent)
    }
}
