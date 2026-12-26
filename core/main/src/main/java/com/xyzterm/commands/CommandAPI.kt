package com.xyzterm.commands

import android.app.Activity
import com.xyzterm.icons.Icon

open class ActionContext(open val currentActivity: Activity)

abstract class Command {
    abstract val id: String
    open val prefix: String? = null

    abstract fun getLabel(): String

    abstract fun getIcon(): Icon

    abstract fun action(context: ActionContext)

    open fun isEnabled(): Boolean = true

    open fun isSupported(): Boolean = true

    open val preferText: Boolean = false

    open val childCommands: List<Command> = emptyList()

    open fun getChildSearchPlaceholder(): String? = null

    open val sectionId: Int = 0
    open val defaultKeybinds: KeyCombination? = null

    open val repeatOnHold: Boolean = false

    open fun onLongClick(context: ActionContext): Boolean = false

    /** Executes this command's action. */
    fun performCommand(context: ActionContext) {
        action(context)
    }

    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (javaClass != other?.javaClass) return false

        other as Command
        return id == other.id
    }

    override fun hashCode(): Int = id.hashCode()
}

abstract class GlobalCommand : Command()
