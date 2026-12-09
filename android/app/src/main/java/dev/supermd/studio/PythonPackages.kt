package dev.supermd.studio

import android.app.Application
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** Python packages the person installed on demand. Jobs outlive the screen that
 * started them, so leaving Settings never cancels a download half way. */
internal object PythonPackages {
    /** The chips; scipy has no Android build for Python 3.13 yet. */
    val popular = listOf("numpy", "pandas", "matplotlib", "sympy", "seaborn")

    enum class Job { Install, Update, Remove }
    data class Outcome(val job: Job, val name: String, val ok: Boolean, val details: String)
    data class State(
        val packages: List<Pair<String, String>> = emptyList(),
        val loaded: Boolean = false,
        val busy: Pair<Job, String>? = null,
        val outcome: Outcome? = null,
    )

    private val flow = MutableStateFlow(State())
    val state: StateFlow<State> = flow
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    fun has(name: String) = flow.value.packages.any { it.first.equals(name, ignoreCase = true) }

    fun refresh(app: Application) {
        if (flow.value.busy != null) return
        scope.launch { request(app, "list", "", null) }
    }

    /** Runs [job] for [name]; [done] hears whether it worked (on a worker thread). */
    fun run(app: Application, job: Job, name: String, done: ((Boolean) -> Unit)? = null) {
        val spec = name.trim()
        if (spec.isEmpty() || flow.value.busy != null) return
        flow.update { it.copy(busy = job to spec, outcome = null) }
        scope.launch {
            val op = when (job) { Job.Install -> "install"; Job.Update -> "update"; Job.Remove -> "remove" }
            val ok = request(app, op, spec, job)
            done?.invoke(ok)
        }
    }

    private suspend fun request(app: Application, op: String, spec: String, job: Job?): Boolean {
        val result = runCatching { PythonCellRunner.packages(app, scope, op, spec) }
        val json = result.getOrNull()
        val list = json?.optJSONArray("packages")?.let { array ->
            (0 until array.length()).map { array.getJSONObject(it).let { item -> item.getString("name") to item.getString("version") } }
        }
        val ok = json?.optBoolean("ok") == true
        val details = json?.let { (it.optJSONArray("log")?.let { log -> (0 until log.length()).joinToString("\n") { i -> log.getString(i) } } ?: "") +
            it.optString("error").let { error -> if (error.isEmpty()) "" else "\n$error" } }?.trim()
            ?: result.exceptionOrNull()?.message.orEmpty()
        flow.update { current ->
            current.copy(
                packages = list ?: current.packages,
                loaded = list != null || current.loaded,
                busy = null,
                outcome = job?.let { Outcome(it, spec, ok, details) },
            )
        }
        return ok
    }
}
