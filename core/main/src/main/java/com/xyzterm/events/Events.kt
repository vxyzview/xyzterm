package com.xyzterm.events

import com.xyzterm.settings.debugOptions.LogEntry
import com.xyzterm.theme.ThemeHolder
import com.xyzterm.utils.logError
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.reflect.KClass

/** Base interface for all events in the application. */
interface Event

/** General application-level events. */
sealed interface AppEvent : Event {

    /** Event triggered when the application theme changes. */
    data class ThemeChanged(val newTheme: ThemeHolder, val oldTheme: ThemeHolder?) : AppEvent

    /** Event triggered when the application language changes. */
    data class LanguageChanged(val newLanguage: Locale, val oldLanguage: Locale?) : AppEvent

    /** Event triggered when a log entry is written to the application debug logs. */
    data class LogEntryWritten(val logEntry: LogEntry, val extensionId: String?) : AppEvent
}

/** Represents a subscription to an event. */
interface EventSubscription {
    /** Unsubscribes from the event. */
    fun unsubscribe()
}

/** Central event bus for the application. */
object Events {

    // Subscribers register on the main thread while publishers iterate from
    // DefaultScope, so both the map and each listener list must be concurrent:
    // CopyOnWriteArrayList also lets unsubscribe run during a publish.
    @PublishedApi
    internal val listeners = ConcurrentHashMap<KClass<out Event>, CopyOnWriteArrayList<suspend (Event) -> Unit>>()

    /**
     * Subscribes to events of type [T].
     *
     * @param T The type of [Event] to subscribe to.
     * @param listener The listener function to be called when the event is published.
     * @return An [EventSubscription] object that can be used to unsubscribe.
     */
    inline fun <reified T : Event> subscribe(noinline listener: suspend (T) -> Unit): EventSubscription {
        val list = listeners.computeIfAbsent(T::class) { CopyOnWriteArrayList() }

        val wrapper: suspend (Event) -> Unit = { listener(it as T) }

        list += wrapper

        return object : EventSubscription {
            override fun unsubscribe() {
                list -= wrapper
            }
        }
    }

    /**
     * Triggers an event for all subscribed listeners.
     *
     * @param event The event to trigger.
     */
    suspend fun publish(event: Event) {
        listeners
            .filterKeys { it.isInstance(event) }
            .values
            .flatten()
            .forEach { listener ->
                try {
                    listener(event)
                } catch (t: Throwable) {
                    logError(t, "Listener failed for ${event::class.simpleName}")
                }
            }
    }
}
