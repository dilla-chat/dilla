package chat.dilla.app

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/**
 * The instance's passkey page in a Custom Tab over Sign In, through the plain intent protocol (no library: a browser that knows Custom Tabs shows
 * one, another its own view). Its answer brings the app back over the tab, which closes it; the app seen again while the page is still waited
 * for means the tab was closed by hand. It follows the page in the activity's own scope, which runs on while the tab covers the app.
 */
class PasskeyTab(private val activity: ComponentActivity) {
    private var shown: String? = null

    /** Follows [model]'s page until the returned job is cancelled (the page of Sign In is left). */
    fun follow(model: SignInModel): Job {
        val seenAgain = LifecycleEventObserver { _, event -> if (event == Lifecycle.Event.ON_RESUME && shown != null && model.passkeyPage.value != null) model.passkeyPageClosed() }
        activity.lifecycle.addObserver(seenAgain)
        val job = activity.lifecycleScope.launch {
            model.passkeyPage.collect { page ->
                when {
                    page != null && page != shown -> { shown = page; activity.startActivity(customTab(page)) }
                    page == null && shown != null -> {
                        shown = null
                        // The answer came while the tab covers the app: the app comes back over it, which closes the tab.
                        if (!activity.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) {
                            activity.startActivity(Intent(activity, activity::class.java).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP))
                        }
                    }
                }
            }
        }
        job.invokeOnCompletion { activity.runOnUiThread { activity.lifecycle.removeObserver(seenAgain) } }
        return job
    }

    private fun customTab(page: String) = Intent(Intent.ACTION_VIEW, Uri.parse(page))
        // The Custom Tabs protocol's own extra: with it a browser that knows Custom Tabs opens a tab in the app's task.
        .putExtras(Bundle().apply { putBinder(SESSION, null) })

    private companion object {
        const val SESSION = "android.support.customtabs.extra.SESSION"
    }
}
