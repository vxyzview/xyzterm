package com.xyzterm.resources

import android.app.Application
import android.content.Context
import androidx.core.content.ContextCompat
import kotlinx.coroutines.DelicateCoroutinesApi

typealias drawables = R.drawable

typealias strings = R.string

@OptIn(DelicateCoroutinesApi::class)
object Res {
    @JvmField var application: Application? = null
}

fun Int.getString(context: Context = Res.application!!): String {
    return ContextCompat.getString(context, this)
}

fun Int.getFilledString(vararg args: Any?, context: Context = Res.application!!): String {
    return this.getString(context).fillPlaceholders(*args)
}

fun String.fillPlaceholders(vararg args: Any?): String {
    return String.format(this, args)
}
