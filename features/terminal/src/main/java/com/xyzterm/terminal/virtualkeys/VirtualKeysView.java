package com.xyzterm.terminal.virtualkeys;

import android.annotation.SuppressLint;
import android.content.Context;
import android.graphics.drawable.GradientDrawable;
import android.os.Handler;
import android.os.Looper;
import android.util.AttributeSet;
import android.util.TypedValue;
import android.view.HapticFeedbackConstants;
import android.view.LayoutInflater;
import android.view.MotionEvent;
import android.view.Gravity;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.GridLayout;
import android.widget.PopupWindow;

import androidx.annotation.NonNull;
import androidx.annotation.Nullable;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.stream.Collectors;

/**
 * A {@link View} showing extra keys (such as Escape, Ctrl, Alt) not normally available on an Android soft
 * keyboards.
 * <p>
 * To use it, add following to a layout file and import it in your activity layout file or inflate
 * it with a {@link androidx.viewpager.widget.ViewPager}.:
 * {@code
 * <?xml version="1.0" encoding="utf-8"?>
 * <com.termux.shared.terminal.io.extrakeys.VirtualKeysView xmlns:android="http://schemas.android.com/apk/res/android"
 * android:id="@+id/extra_keys"
 * style="?android:attr/buttonBarStyle"
 * android:layout_width="match_parent"
 * android:layout_height="match_parent"
 * android:layout_alignParentBottom="true"
 * android:orientation="horizontal" />
 * }
 * <p>
 * Then in your activity, get its reference by a call to {@link android.app.Activity#findViewById(int)}
 * or {@link LayoutInflater#inflate(int, ViewGroup)} if using {@link androidx.viewpager.widget.ViewPager}.
 * Then call {@link #setVirtualKeysViewClient(IVirtualKeysView)} and pass it the implementation of
 * {@link IVirtualKeysView} so that you can receive callbacks. You can also override other values set
 * in {@link VirtualKeysView#VirtualKeysView(Context, AttributeSet)} by calling the respective functions.
 * If you extend {@link VirtualKeysView}, you can also set them in the constructor, but do call super().
 * <p>
 * After this you will have to make a call to {@link VirtualKeysView#reload(VirtualKeysInfo) and pass
 * it the {@link VirtualKeysInfo} to load and display the extra keys. Read its class javadocs for more
 * info on how to create it.
 * <p>
 * Termux app defines the view in res/layout/view_terminal_toolbar_extra_keys and
 * inflates it in TerminalToolbarViewPager.instantiateItem() and sets the {@link VirtualKeysView} client
 * and calls {@link VirtualKeysView#reload(VirtualKeysInfo).
 * The {@link VirtualKeysInfo} is created by TermuxAppSharedProperties.setVirtualKeys().
 * Then its got and the view height is adjusted in TermuxActivity.setTerminalToolbarHeight().
 * The client used is TermuxTerminalVirtualKeys, which extends
 * {TerminalVirtualKeys} to handle Termux app specific logic and
 * leave the rest to the super class.
 */
public final class VirtualKeysView extends GridLayout {

    /**
     * Defines the default value for {@link #mButtonTextColor}.
     */
    public static final int DEFAULT_BUTTON_TEXT_COLOR = 0xFFFFFFFF;
    /**
     * Defines the default value for {@link #mButtonActiveTextColor}.
     */
    public static final int DEFAULT_BUTTON_ACTIVE_TEXT_COLOR = 0xFFf44336;
    /**
     * Defines the default value for {@link #mButtonBackgroundColor}.
     */
    public static final int DEFAULT_BUTTON_BACKGROUND_COLOR = 0x00000000;
    /**
     * Defines the default value for {@link #mButtonActiveBackgroundColor}.
     */
    public static final int DEFAULT_BUTTON_ACTIVE_BACKGROUND_COLOR = 0xFF7F7F7F;
    /**
     * Defines the minimum allowed duration in milliseconds for {@link #mLongPressTimeout}.
     */
    public static final int MIN_LONG_PRESS_DURATION = 200;
    /**
     * Defines the maximum allowed duration in milliseconds for {@link #mLongPressTimeout}.
     */
    public static final int MAX_LONG_PRESS_DURATION = 3000;
    /**
     * Defines the fallback duration in milliseconds for {@link #mLongPressTimeout}.
     */
    public static final int FALLBACK_LONG_PRESS_DURATION = 400;
    /**
     * Defines the minimum allowed duration in milliseconds for {@link #mLongPressRepeatDelay}.
     */
    public static final int MIN_LONG_PRESS__REPEAT_DELAY = 5;
    /**
     * Defines the maximum allowed duration in milliseconds for {@link #mLongPressRepeatDelay}.
     */
    public static final int MAX_LONG_PRESS__REPEAT_DELAY = 2000;
    /**
     * Defines the default duration in milliseconds for {@link #mLongPressRepeatDelay}.
     */
    public static final int DEFAULT_LONG_PRESS_REPEAT_DELAY = 80;
    /**
     * The implementation of the {@link IVirtualKeysView} that acts as a client for the {@link
     * VirtualKeysView}.
     */
    private IVirtualKeysView mVirtualKeysViewClient;
    /**
     * The map for the {@link SpecialButton} and their {@link SpecialButtonState}. Defaults to the one
     * returned by {@link #getDefaultSpecialButtons(VirtualKeysView)}.
     */
    private Map<SpecialButton, SpecialButtonState> mSpecialButtons;
    /**
     * The keys for the {@link SpecialButton} added to {@link #mSpecialButtons}. This is automatically
     * set when the call to {@link #setSpecialButtons(Map)} is made.
     */
    private Set<String> mSpecialButtonsKeys;
    /**
     * The list of keys for which auto repeat of key should be triggered if its extra keys button is
     * long pressed. This is done by calling {@link IVirtualKeysView#onVirtualKeyButtonClick(View,
     * VirtualKeyButton, Button)} every {@link #mLongPressRepeatDelay} seconds after {@link
     * #mLongPressTimeout} has passed. The default keys are defined by {@link
     * VirtualKeysConstants#PRIMARY_REPETITIVE_KEYS}.
     */
    private List<String> mRepetitiveKeys;
    /**
     * The text color for the extra keys button. Defaults to {@link #DEFAULT_BUTTON_TEXT_COLOR}.
     */
    private int mButtonTextColor;
    /**
     * The text color for the extra keys button when its active. Defaults to {@link
     * #DEFAULT_BUTTON_ACTIVE_TEXT_COLOR}.
     */
    private int mButtonActiveTextColor;
    /**
     * The background color for the extra keys button. Defaults to {@link
     * #DEFAULT_BUTTON_BACKGROUND_COLOR}.
     */
    private int mButtonBackgroundColor;
    /**
     * The background color for the extra keys button when its active. Defaults to {@link
     * #DEFAULT_BUTTON_ACTIVE_BACKGROUND_COLOR}.
     */
    private int mButtonActiveBackgroundColor;
    private int mNormalKeyTextColor = 0xFFE6E1DA;
    private int mNormalKeyBackgroundColor = 0xFF2C2824;
    private int mArrowKeyTextColor = 0xFFD4AB88;
    private int mArrowKeyBackgroundColor = 0xFF362F25;

    /** Gap around each key so pill-shaped keys do not touch their neighbours. */
    private int keyGapPx() {
        return Math.max(1, Math.round(getResources().getDisplayMetrics().density * 2f));
    }

    /** Builds the rounded key surface. Kept as a GradientDrawable so pressed/active states can recolor in place. */
    private GradientDrawable createKeyBackground(int color) {
        return createKeyBackground(color, 14f);
    }

    private GradientDrawable createKeyBackground(int color, float radiusDp) {
        GradientDrawable background = new GradientDrawable();
        background.setShape(GradientDrawable.RECTANGLE);
        background.setCornerRadius(getResources().getDisplayMetrics().density * radiusDp);
        background.setColor(color);
        return background;
    }

    /**
     * Recolors a key without replacing its rounded background. Used by the touch handler and by the special-button
     * state so Ctrl/Alt/Shift keep their pill shape when armed.
     */
    public void setButtonBackground(View button, int color) {
        if (button.getBackground() instanceof GradientDrawable) {
            ((GradientDrawable) button.getBackground()).setColor(color);
            button.invalidate();
        } else {
            button.setBackground(createKeyBackground(color));
        }
    }
    /**
     * Defines whether text for the extra keys button should be all capitalized automatically.
     */
    private boolean mButtonTextAllCaps = true;
    /**
     * Defines the duration in milliseconds before a press turns into a long press. The default
     * duration used is the one returned by a call to {@link ViewConfiguration#getLongPressTimeout()}
     * which will return the system defined duration which can be changed in accessibility settings.
     * The duration must be in between {@link #MIN_LONG_PRESS_DURATION} and {@link
     * #MAX_LONG_PRESS_DURATION}, otherwise {@link #FALLBACK_LONG_PRESS_DURATION} is used.
     */
    private int mLongPressTimeout;
    /**
     * Defines the duration in milliseconds for the delay between trigger of each repeat of {@link
     * #mRepetitiveKeys}. The default value is defined by {@link #DEFAULT_LONG_PRESS_REPEAT_DELAY}.
     * The duration must be in between {@link #MIN_LONG_PRESS__REPEAT_DELAY} and {@link
     * #MAX_LONG_PRESS__REPEAT_DELAY}, otherwise {@link #DEFAULT_LONG_PRESS_REPEAT_DELAY} is used.
     */
    private int mLongPressRepeatDelay;
    /**
     * The popup window shown if {@link VirtualKeyButton#getPopup()} returns a {@code non-null} value
     * and a swipe up action is done on an extra key.
     */
    private PopupWindow mPopupWindow;

    private ScheduledExecutorService mScheduledExecutor;
    private Handler mHandler;
    private SpecialButtonsLongHoldRunnable mSpecialButtonsLongHoldRunnable;
    private int mLongPressCount;

    public VirtualKeysView(Context context, AttributeSet attrs) {
        super(context, attrs);

        setRepetitiveKeys(VirtualKeysConstants.PRIMARY_REPETITIVE_KEYS);
        setSpecialButtons(getDefaultSpecialButtons(this));
        setButtonColors(
                DEFAULT_BUTTON_TEXT_COLOR,
                DEFAULT_BUTTON_ACTIVE_TEXT_COLOR,
                DEFAULT_BUTTON_BACKGROUND_COLOR,
                DEFAULT_BUTTON_ACTIVE_BACKGROUND_COLOR);
        setLongPressTimeout(ViewConfiguration.getLongPressTimeout());
        setLongPressRepeatDelay(DEFAULT_LONG_PRESS_REPEAT_DELAY);
    }

    /**
     * Set the {@link VirtualKeysView} button colors.
     *
     * @param buttonTextColor             The value for {@link #mButtonTextColor}.
     * @param buttonActiveTextColor       The value for {@link #mButtonActiveTextColor}.
     * @param buttonBackgroundColor       The value for {@link #mButtonBackgroundColor}.
     * @param buttonActiveBackgroundColor The value for {@link #mButtonActiveBackgroundColor}.
     */
    public void setButtonColors(
            int buttonTextColor,
            int buttonActiveTextColor,
            int buttonBackgroundColor,
            int buttonActiveBackgroundColor) {
        mButtonTextColor = buttonTextColor;
        mButtonActiveTextColor = buttonActiveTextColor;
        mButtonBackgroundColor = buttonBackgroundColor;
        mButtonActiveBackgroundColor = buttonActiveBackgroundColor;
    }

    public void setNormalKeyColors(int backgroundColor, int textColor) {
        mNormalKeyBackgroundColor = backgroundColor;
        mNormalKeyTextColor = textColor;
    }

    public void setArrowKeyColors(int backgroundColor, int textColor) {
        mArrowKeyBackgroundColor = backgroundColor;
        mArrowKeyTextColor = textColor;
    }

    private int baseBackgroundColor(View view) {
        Object tag = view.getTag();
        return tag instanceof Integer ? (Integer) tag : mButtonBackgroundColor;
    }

    /**
     * Get the default map that can be used for {@link #mSpecialButtons}.
     */
    @NonNull
    public Map<SpecialButton, SpecialButtonState> getDefaultSpecialButtons(
            VirtualKeysView extraKeysView) {
        return new HashMap<SpecialButton, SpecialButtonState>() {
            {
                put(SpecialButton.CTRL, new SpecialButtonState(extraKeysView));
                put(SpecialButton.ALT, new SpecialButtonState(extraKeysView));
                put(SpecialButton.SHIFT, new SpecialButtonState(extraKeysView));
                put(SpecialButton.FN, new SpecialButtonState(extraKeysView));
            }
        };
    }

    /**
     * Get {@link #mVirtualKeysViewClient}.
     */
    public IVirtualKeysView getVirtualKeysViewClient() {
        return mVirtualKeysViewClient;
    }

    /**
     * Set {@link #mVirtualKeysViewClient}.
     */
    public void setVirtualKeysViewClient(IVirtualKeysView extraKeysViewClient) {
        mVirtualKeysViewClient = extraKeysViewClient;
    }

    /**
     * Get {@link #mRepetitiveKeys}.
     */
    public List<String> getRepetitiveKeys() {
        if (mRepetitiveKeys == null) return null;
        return mRepetitiveKeys.stream().map(String::new).collect(Collectors.toList());
    }

    /**
     * Set {@link #mRepetitiveKeys}. Must not be {@code null}.
     */
    public void setRepetitiveKeys(@NonNull List<String> repetitiveKeys) {
        mRepetitiveKeys = repetitiveKeys;
    }

    /**
     * Get {@link #mSpecialButtons}.
     */
    public Map<SpecialButton, SpecialButtonState> getSpecialButtons() {
        if (mSpecialButtons == null) return null;
        return mSpecialButtons.entrySet().stream()
                .collect(Collectors.toMap(Map.Entry::getKey, Map.Entry::getValue));
    }

    /**
     * Set {@link #mSpecialButtonsKeys}. Must not be {@code null}.
     */
    public void setSpecialButtons(@NonNull Map<SpecialButton, SpecialButtonState> specialButtons) {
        mSpecialButtons = specialButtons;
        mSpecialButtonsKeys =
                this.mSpecialButtons.keySet().stream()
                        .map(SpecialButton::key)
                        .collect(Collectors.toSet());
    }

    /**
     * Get {@link #mSpecialButtonsKeys}.
     */
    public Set<String> getSpecialButtonsKeys() {
        if (mSpecialButtonsKeys == null) return null;
        return mSpecialButtonsKeys.stream().map(String::new).collect(Collectors.toSet());
    }

    /**
     * Get {@link #mButtonTextColor}.
     */
    public int getButtonTextColor() {
        return mButtonTextColor;
    }

    /**
     * Set {@link #mButtonTextColor}.
     */
    public void setButtonTextColor(int buttonTextColor) {
        mButtonTextColor = buttonTextColor;
    }

    /**
     * Get {@link #mButtonActiveTextColor}.
     */
    public int getButtonActiveTextColor() {
        return mButtonActiveTextColor;
    }

    /**
     * Set {@link #mButtonActiveTextColor}.
     */
    public void setButtonActiveTextColor(int buttonActiveTextColor) {
        mButtonActiveTextColor = buttonActiveTextColor;
    }

    /**
     * Get {@link #mButtonBackgroundColor}.
     */
    public int getButtonBackgroundColor() {
        return mButtonBackgroundColor;
    }

    /**
     * Set {@link #mButtonBackgroundColor}.
     */
    public void setButtonBackgroundColor(int buttonBackgroundColor) {
        mButtonBackgroundColor = buttonBackgroundColor;
    }

    /**
     * Get {@link #mButtonActiveBackgroundColor}.
     */
    public int getButtonActiveBackgroundColor() {
        return mButtonActiveBackgroundColor;
    }

    /**
     * Set {@link #mButtonActiveBackgroundColor}.
     */
    public void setButtonActiveBackgroundColor(int buttonActiveBackgroundColor) {
        mButtonActiveBackgroundColor = buttonActiveBackgroundColor;
    }

    /**
     * Set {@link #mButtonTextAllCaps}.
     */
    public void setButtonTextAllCaps(boolean buttonTextAllCaps) {
        mButtonTextAllCaps = buttonTextAllCaps;
    }

    /**
     * Get {@link #mLongPressTimeout}.
     */
    public int getLongPressTimeout() {
        return mLongPressTimeout;
    }

    /**
     * Set {@link #mLongPressTimeout}.
     */
    public void setLongPressTimeout(int longPressDuration) {
        if (longPressDuration >= MIN_LONG_PRESS_DURATION
                && longPressDuration <= MAX_LONG_PRESS_DURATION) {
            mLongPressTimeout = longPressDuration;
        } else {
            mLongPressTimeout = FALLBACK_LONG_PRESS_DURATION;
        }
    }

    /**
     * Get {@link #mLongPressRepeatDelay}.
     */
    public int getLongPressRepeatDelay() {
        return mLongPressRepeatDelay;
    }

    /**
     * Set {@link #mLongPressRepeatDelay}.
     */
    public void setLongPressRepeatDelay(int longPressRepeatDelay) {
        if (mLongPressRepeatDelay >= MIN_LONG_PRESS__REPEAT_DELAY
                && mLongPressRepeatDelay <= MAX_LONG_PRESS__REPEAT_DELAY) {
            mLongPressRepeatDelay = longPressRepeatDelay;
        } else {
            mLongPressRepeatDelay = DEFAULT_LONG_PRESS_REPEAT_DELAY;
        }
    }

    /**
     * Reload this instance of {@link VirtualKeysView} with the info passed in {@code extraKeysInfo}.
     *
     * @param extraKeysInfo The {@link VirtualKeysInfo} that defines the necessary info for the extra
     *                      keys.
     */
    @SuppressLint("ClickableViewAccessibility")
    public void reload(VirtualKeysInfo extraKeysInfo) {
        if (extraKeysInfo == null) return;

        for (SpecialButtonState state : mSpecialButtons.values()) state.buttons = new ArrayList<>();

        removeAllViews();

        VirtualKeyButton[][] buttons = extraKeysInfo.getMatrix();

        setRowCount(buttons.length);
        setColumnCount(maximumLength(buttons));

        for (int row = 0; row < buttons.length; row++) {
            for (int col = 0; col < buttons[row].length; col++) {
                final VirtualKeyButton buttonInfo = buttons[row][col];

                Button button;
                if (isSpecialButton(buttonInfo)) {
                    button = createSpecialButton(buttonInfo.getKey(), true);
                    if (button == null) return;
                } else {
                    button = new Button(getContext(), null, android.R.attr.buttonBarButtonStyle);
                }

                button.setText(buttonInfo.getDisplay());
                button.setAllCaps(mButtonTextAllCaps);
                button.setPadding(0, 0, 0, 0);
                button.setElevation(0f);
                button.setStateListAnimator(null);
                String keyName = buttonInfo.getKey();
                boolean arrowKey = "UP".equals(keyName) || "DOWN".equals(keyName) || "LEFT".equals(keyName) || "RIGHT".equals(keyName);
                boolean specialKey = isSpecialButton(buttonInfo) || "ESC".equals(keyName) || "TAB".equals(keyName);
                int keyTextColor;
                int keyBackgroundColor;
                float cornerRadius;
                if (arrowKey) {
                    keyTextColor = mArrowKeyTextColor;
                    keyBackgroundColor = mArrowKeyBackgroundColor;
                    cornerRadius = 24f;
                } else if (specialKey) {
                    keyTextColor = mButtonTextColor;
                    keyBackgroundColor = mButtonBackgroundColor;
                    cornerRadius = 14f;
                } else {
                    keyTextColor = mNormalKeyTextColor;
                    keyBackgroundColor = mNormalKeyBackgroundColor;
                    cornerRadius = 14f;
                }
                button.setTextColor(keyTextColor);
                button.setTag(keyBackgroundColor);
                button.setBackground(createKeyBackground(keyBackgroundColor, cornerRadius));
                if ("/".equals(keyName) || "-".equals(keyName)) {
                    button.setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f);
                } else {
                    button.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f);
                }

                button.setOnClickListener(
                        view -> {
                            performVirtualKeyButtonHapticFeedback(view, buttonInfo, button);
                            onAnyVirtualKeyButtonClick(view, buttonInfo, button);
                        });

                button.setOnTouchListener(
                        (view, event) -> {
                            switch (event.getAction()) {
                                case MotionEvent.ACTION_DOWN:
                                    setButtonBackground(view, mButtonActiveBackgroundColor);
                                    // Start long press scheduled executors which will be stopped in
                                    // next MotionEvent
                                    startScheduledExecutors(view, buttonInfo, button);
                                    return true;

                                case MotionEvent.ACTION_MOVE:
                                    if (buttonInfo.getPopup() != null) {
                                        // Show popup on swipe up
                                        if (mPopupWindow == null && event.getY() < 0) {
                                            stopScheduledExecutors();
                                            setButtonBackground(view, baseBackgroundColor(view));
                                            showPopup(view, buttonInfo.getPopup());
                                        }
                                        if (mPopupWindow != null && event.getY() > 0) {
                                            setButtonBackground(view, mButtonActiveBackgroundColor);
                                            dismissPopup();
                                        }
                                    }
                                    return true;

                                case MotionEvent.ACTION_CANCEL:
                                    setButtonBackground(view, baseBackgroundColor(view));
                                    stopScheduledExecutors();
                                    return true;

                                case MotionEvent.ACTION_UP:
                                    setButtonBackground(view, baseBackgroundColor(view));
                                    stopScheduledExecutors();
                                    // If ACTION_UP up was not from a repetitive key or was with a
                                    // key with a popup
                                    // button
                                    if (mLongPressCount == 0 || mPopupWindow != null) {
                                        // Trigger popup button click if swipe up complete
                                        if (mPopupWindow != null) {
                                            dismissPopup();
                                            if (buttonInfo.getPopup() != null) {
                                                onAnyVirtualKeyButtonClick(view, buttonInfo.getPopup(), button);
                                            }
                                        } else {
                                            view.performClick();
                                        }
                                    }
                                    return true;

                                default:
                                    return true;
                            }
                        });

                LayoutParams param = new GridLayout.LayoutParams();
                param.width = 0;
                param.height = 0;
                int gap = keyGapPx();
                param.setMargins(gap, gap, gap, gap);
                param.columnSpec = GridLayout.spec(col, GridLayout.FILL, 1.f);
                param.rowSpec = GridLayout.spec(row, GridLayout.FILL, 1.f);
                button.setLayoutParams(param);

                addView(button);
            }
        }
    }

    private void performVirtualKeyButtonHapticFeedback(
            View view, VirtualKeyButton buttonInfo, Button button) {
        if (mVirtualKeysViewClient != null) {
            // If client handled the feedback, then just return
            if (mVirtualKeysViewClient.performVirtualKeyButtonHapticFeedback(view, buttonInfo, button))
                return;
        }

        // The platform applies the user's touch-feedback setting to performHapticFeedback.
        button.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP);
    }

    private void onAnyVirtualKeyButtonClick(
            View view, @NonNull VirtualKeyButton buttonInfo, Button button) {
        if (isSpecialButton(buttonInfo)) {
            if (mLongPressCount > 0) return;
            SpecialButtonState state = mSpecialButtons.get(SpecialButton.valueOf(buttonInfo.getKey()));
            if (state == null) return;

            // Toggle active state and disable lock state if new state is not active
            state.setIsActive(!state.isActive);
            if (!state.isActive) state.setIsLocked(false);
        } else {
            onVirtualKeyButtonClick(view, buttonInfo, button);
        }
    }

    private void onVirtualKeyButtonClick(View view, VirtualKeyButton buttonInfo, Button button) {
        if (mVirtualKeysViewClient != null)
            mVirtualKeysViewClient.onVirtualKeyButtonClick(view, buttonInfo, button);
    }

    private void startScheduledExecutors(View view, VirtualKeyButton buttonInfo, Button button) {
        stopScheduledExecutors();
        mLongPressCount = 0;
        if (mRepetitiveKeys.contains(buttonInfo.getKey())) {
            // Auto repeat key if long pressed until ACTION_UP stops it by calling
            // stopScheduledExecutors.
            // Currently, only one (last) repeat key can run at a time. Old ones are stopped.
            mScheduledExecutor = Executors.newSingleThreadScheduledExecutor();
            mScheduledExecutor.scheduleWithFixedDelay(
                    () -> {
                        mLongPressCount++;
                        onVirtualKeyButtonClick(view, buttonInfo, button);
                    },
                    mLongPressTimeout,
                    mLongPressRepeatDelay,
                    TimeUnit.MILLISECONDS);
        } else if (isSpecialButton(buttonInfo)) {
            // Lock the key if long pressed by running mSpecialButtonsLongHoldRunnable after
            // waiting for mLongPressTimeout milliseconds. If user does not long press, then the
            // ACTION_UP triggered will cancel the runnable by calling stopScheduledExecutors before
            // it has a chance to run.
            SpecialButtonState state = mSpecialButtons.get(SpecialButton.valueOf(buttonInfo.getKey()));
            if (state == null) return;
            if (mHandler == null) mHandler = new Handler(Looper.getMainLooper());
            mSpecialButtonsLongHoldRunnable = new SpecialButtonsLongHoldRunnable(state);
            mHandler.postDelayed(mSpecialButtonsLongHoldRunnable, mLongPressTimeout);
        }
    }

    private void stopScheduledExecutors() {
        if (mScheduledExecutor != null) {
            mScheduledExecutor.shutdownNow();
            mScheduledExecutor = null;
        }

        if (mSpecialButtonsLongHoldRunnable != null && mHandler != null) {
            mHandler.removeCallbacks(mSpecialButtonsLongHoldRunnable);
            mSpecialButtonsLongHoldRunnable = null;
        }
    }

    void showPopup(View view, VirtualKeyButton extraButton) {
        int width = view.getMeasuredWidth();
        int height = view.getMeasuredHeight();
        Button button;
        if (isSpecialButton(extraButton)) {
            button = createSpecialButton(extraButton.getKey(), false);
            if (button == null) return;
        } else {
            button = new Button(getContext(), null, android.R.attr.buttonBarButtonStyle);
            button.setTextColor(mButtonTextColor);
        }
        button.setText(extraButton.getDisplay());
        button.setAllCaps(mButtonTextAllCaps);
        button.setPadding(0, 0, 0, 0);
        button.setMinHeight(0);
        button.setMinWidth(0);
        button.setMinimumWidth(0);
        button.setMinimumHeight(0);
        button.setWidth(width);
        button.setHeight(height);
        button.setBackground(createKeyBackground(mButtonActiveBackgroundColor));
        mPopupWindow = new PopupWindow(this);
        mPopupWindow.setWidth(LayoutParams.WRAP_CONTENT);
        mPopupWindow.setHeight(LayoutParams.WRAP_CONTENT);
        mPopupWindow.setContentView(button);
        mPopupWindow.setOutsideTouchable(true);
        mPopupWindow.setFocusable(false);
        mPopupWindow.showAsDropDown(view, 0, -2 * height, Gravity.NO_GRAVITY);
    }

    private void dismissPopup() {
        mPopupWindow.setContentView(null);
        mPopupWindow.dismiss();
        mPopupWindow = null;
    }

    /**
     * Check whether a {@link VirtualKeyButton} is a {@link SpecialButton}.
     */
    public boolean isSpecialButton(VirtualKeyButton button) {
        return mSpecialButtonsKeys.contains(button.getKey());
    }

    private Button createSpecialButton(String buttonKey, boolean needUpdate) {
        SpecialButtonState state = mSpecialButtons.get(SpecialButton.valueOf(buttonKey));
        if (state == null) return null;
        state.setIsCreated(true);
        Button button = new Button(getContext(), null, android.R.attr.buttonBarButtonStyle);
        button.setTextColor(state.isActive ? mButtonActiveTextColor : mButtonTextColor);
        button.setTag(mButtonBackgroundColor);
        button.setBackground(createKeyBackground(mButtonBackgroundColor, 14f));
        button.setElevation(0f);
        button.setStateListAnimator(null);
        if (needUpdate) {
            state.buttons.add(button);
        }
        return button;
    }

    /**
     * General util function to compute the longest column length in a matrix.
     */
    static int maximumLength(Object[][] matrix) {
        int m = 0;
        for (Object[] row : matrix) m = Math.max(m, row.length);
        return m;
    }

    /**
     * Read whether {@link SpecialButton} registered in {@link #mSpecialButtons} is active or not.
     *
     * @param specialButton   The {@link SpecialButton} to read.
     * @param autoSetInActive Set to {@code true} if {@link SpecialButtonState#isActive} should be set
     *                        {@code false} if button is not locked.
     * @return Returns {@code null} if button does not exist in {@link #mSpecialButtons}. If button
     * exists, then returns {@code true} if the button is created in {@link VirtualKeysView} and
     * is active, otherwise {@code false}.
     */
    @Nullable
    public Boolean readSpecialButton(SpecialButton specialButton, boolean autoSetInActive) {
        SpecialButtonState state = mSpecialButtons.get(specialButton);
        if (state == null) return null;

        if (!state.isCreated || !state.isActive) return false;

        // Disable active state only if not locked
        if (autoSetInActive && !state.isLocked) state.setIsActive(false);

        return true;
    }

    private class SpecialButtonsLongHoldRunnable implements Runnable {
        private final SpecialButtonState mState;

        public SpecialButtonsLongHoldRunnable(SpecialButtonState state) {
            mState = state;
        }

        public void run() {
            // Toggle active and lock state
            mState.setIsLocked(!mState.isActive);
            mState.setIsActive(!mState.isActive);
            mLongPressCount++;
        }
    }

    /**
     * The client for the {@link VirtualKeysView}.
     */
    public interface IVirtualKeysView {

        /**
         * This is called by {@link VirtualKeysView} when a button is clicked. This is also called for
         * {@link #mRepetitiveKeys} and {@link VirtualKeyButton} that have a popup set. However, this is
         * not called for {@link #mSpecialButtons}, whose state can instead be read via a call to {@link
         * #readSpecialButton(SpecialButton, boolean)}.
         *
         * @param view       The view that was clicked.
         * @param buttonInfo The {@link VirtualKeyButton} for the button that was clicked. The button
         *                   may be a {@link VirtualKeyButton#KEY_MACRO} set which can be checked with a call to
         *                   {@link VirtualKeyButton#isMacro()}.
         * @param button     The {@link Button} that was clicked.
         */
        void onVirtualKeyButtonClick(View view, VirtualKeyButton buttonInfo, Button button);

        /**
         * This is called by {@link VirtualKeysView} when a button is clicked so that the client can
         * perform any hepatic feedback. This is only called in the {@link Button.OnClickListener} and
         * not for every repeat. Its also called for {@link #mSpecialButtons}.
         *
         * @param view       The view that was clicked.
         * @param buttonInfo The {@link VirtualKeyButton} for the button that was clicked.
         * @param button     The {@link Button} that was clicked.
         * @return Return {@code true} if the client handled the feedback, otherwise {@code false} so
         * that {@link VirtualKeysView#performVirtualKeyButtonHapticFeedback(View, VirtualKeyButton,
         * Button)} can handle it depending on system settings.
         */
        boolean performVirtualKeyButtonHapticFeedback(
                View view, VirtualKeyButton buttonInfo, Button button);
    }
}
