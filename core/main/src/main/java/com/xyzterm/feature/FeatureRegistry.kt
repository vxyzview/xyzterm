package com.xyzterm.feature

import android.app.Activity
import android.app.Application
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import com.xyzterm.BuildConfig
import com.xyzterm.components.compose.m3.XyzDialogTone
import com.xyzterm.icons.XyzIcons
import com.xyzterm.resources.drawables
import com.xyzterm.resources.getString
import com.xyzterm.resources.strings
import com.xyzterm.settings.Preference
import com.xyzterm.utils.application
import com.xyzterm.utils.dialogRes
import kotlin.reflect.KClass

interface Feature {
    fun init(application: Application)

    fun dispose(application: Application) {}

    val toggle: FeatureToggle?
        get() = null
}

data class FeatureToggle(
    val nameRes: Int,
    val key: String,
    val default: Boolean,
    val iconRes: Int,
    val onSwitch: ((Activity, Boolean, onComplete: (Boolean) -> Unit) -> Unit)? = null,
) {
    val state: MutableState<Boolean> by lazy { mutableStateOf(Preference.getBoolean(key, default)) }

    fun setEnable(enable: Boolean) {
        Preference.setBoolean(key, enable)
        state.value = enable
        FeatureRegistry.onToggleChange(key, enable)
    }
}

object FeatureRegistry {
    private val features = mutableMapOf<String, Feature>()
    private val featuresWithoutToggles = mutableListOf<Feature>()
    val toggles = mutableStateListOf<FeatureToggle>()

    init {
        registerToggle(
            FeatureToggle(
                nameRes = strings.debug_options,
                key = "debug_mode",
                default = BuildConfig.DEBUG,
                iconRes = drawables.build,
                onSwitch = { activity, checked, onComplete ->
                    if (checked) {
                        dialogRes(
                            activity = activity,
                            title = strings.attention.getString(),
                            msg = strings.debug_mode_warn.getString(),
                            icon = XyzIcons.Warning,
                            tone = XyzDialogTone.Warning,
                            onCancel = { onComplete(false) },
                            onOk = { onComplete(true) },
                        )
                    } else {
                        onComplete(false)
                    }
                },
            ),
        )
    }

    fun register(feature: Feature) {
        val toggle = feature.toggle
        if (toggle != null) {
            features[toggle.key] = feature
            registerToggle(toggle)
        } else {
            featuresWithoutToggles.add(feature)
        }
    }

    fun initFeatures(application: Application) {
        featuresWithoutToggles.forEach { it.init(application) }
        features.forEach { (key, feature) ->
            if (isEnabled(key)) {
                feature.init(application)
            }
        }
    }

    fun onToggleChange(key: String, enabled: Boolean) {
        val application = application ?: return
        val feature = features[key] ?: return
        if (enabled) {
            feature.init(application)
        } else {
            feature.dispose(application)
        }
    }

    fun registerToggle(toggle: FeatureToggle) {
        if (toggles.any { it.key == toggle.key }) return
        toggles.add(toggle)
    }

    fun isEnabled(key: String): Boolean {
        return toggles.find { it.key == key }?.state?.value ?: false
    }

    /**
     * Toggle keys are plain Boolean preferences, but they are not [com.xyzterm.settings.CachedPreference]s, so a
     * settings restore needs this schema to know their type.
     */
    fun toggleTypes(): Map<String, KClass<*>> = toggles.associate { it.key to Boolean::class }

    /** Re-reads every toggle after a restore wiped or replaced its preference. */
    fun syncToggles() {
        toggles.forEach { it.state.value = Preference.getBoolean(it.key, it.default) }
    }
}
