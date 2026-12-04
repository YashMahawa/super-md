package dev.supermd.studio

import android.app.Application
import android.content.Intent
import android.util.Base64
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import okhttp3.OkHttpClient
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import java.security.KeyStore
import java.security.cert.CertificateFactory
import java.util.UUID
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import javax.net.ssl.SSLContext
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager

/**
 * Real pairing against a locally run `agent-relay`. Skipped unless the host
 * passes the pairing file and the relay's TLS certificate, so CI and ordinary
 * runs are unaffected. `android/tools/agent-pairing-e2e/run.sh` starts the
 * relay and a TLS proxy, then runs this test with:
 *
 *   adb reverse tcp:8443 tcp:8443
 *   am instrument -e relayPairing <base64 JSON> -e relayCert <base64 PEM> ...
 *
 * The test joins the workspace exactly like "Join with pairing file", turns
 * Live Agent access on, opens a scratch note containing [MARKER] and waits
 * for an MCP client on the host to patch it through the relay.
 */
class AgentPairingEndToEndTest {
    @Test fun pairsThroughLocalRelayAndAcceptsAnAgentPatch() {
        val args = InstrumentationRegistry.getArguments()
        val pairing = args.getString("relayPairing")?.let { String(Base64.decode(it, Base64.DEFAULT)) }
        val certificate = args.getString("relayCert")?.let { Base64.decode(it, Base64.DEFAULT) }
        assumeTrue("No local relay pairing supplied", pairing != null && certificate != null)
        val timeoutMs = args.getString("relayTimeoutMs")?.toLongOrNull() ?: 120_000L

        val app = ApplicationProvider.getApplicationContext<Application>()
        val workspace = UUID.randomUUID().toString()
        val scenario = ActivityScenario.launch<MainActivity>(Intent(app, MainActivity::class.java).putExtra("workspace", workspace))
        val model = AtomicReference<StudioViewModel>()
        try {
            scenario.onActivity { owner ->
                val trust = trustOnly(certificate!!)
                val client = OkHttpClient.Builder()
                    .sslSocketFactory(SSLContext.getInstance("TLS").apply { init(null, arrayOf(trust), null) }.socketFactory, trust)
                    .connectTimeout(12, TimeUnit.SECONDS).readTimeout(0, TimeUnit.MILLISECONDS).pingInterval(25, TimeUnit.SECONDS).build()
                owner.agentController.agentRelayClient.client = client
                owner.agentController.agentRelayClient.webSocketFactory = client
                owner.agentAccessState.joinPairingFile(pairing!!, "Emulator end-to-end")
                owner.agentAccessState.setEnabled(true)
                val vm = ViewModelProvider(owner)[StudioViewModel::class.java]
                model.set(vm)
                vm.newNote("Agent scratch", "# Agent scratch\n\n$MARKER\n")
            }
            waitUntil(30_000) { model.get().state.value.active.content.contains(MARKER) }
            scenario.onActivity { it.refreshAgentRelay() }
            waitUntil(30_000) { var connected = false; scenario.onActivity { connected = it.agentRelayState == AgentRelayClient.State.CONNECTED }; connected }
            // The host's MCP client replaces the marker through patch_tab.
            waitUntil(timeoutMs) { model.get().state.value.active.content.contains(PATCHED) }
            val content = model.get().state.value.active.content
            assertTrue(content, !content.contains(MARKER))
            assertEquals("# Agent scratch\n\n$PATCHED\n", content)
        } finally {
            scenario.onActivity { owner ->
                owner.agentAccessState.setEnabled(false)
                owner.agentAccessState.revoke()
                owner.refreshAgentRelay()
                model.get()?.let { vm -> vm.close(vm.state.value.active.id, discardChanges = true) }
            }
            scenario.close()
        }
    }

    private fun trustOnly(pem: ByteArray): X509TrustManager {
        val cert = CertificateFactory.getInstance("X.509").generateCertificate(pem.inputStream())
        val store = KeyStore.getInstance(KeyStore.getDefaultType()).apply { load(null); setCertificateEntry("relay", cert) }
        return TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm()).apply { init(store) }
            .trustManagers.filterIsInstance<X509TrustManager>().single()
    }

    private fun waitUntil(timeoutMs: Long, condition: () -> Boolean) {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (!condition() && System.currentTimeMillis() < deadline) {
            InstrumentationRegistry.getInstrumentation().waitForIdleSync()
            Thread.sleep(100)
        }
        assertTrue("Condition timed out", condition())
    }

    private companion object {
        const val MARKER = "AGENT_E2E_MARKER"
        const val PATCHED = "Edited by an agent over the local relay ✓"
    }
}
