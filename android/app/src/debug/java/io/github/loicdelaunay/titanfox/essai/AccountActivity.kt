package io.github.loicdelaunay.titanfox.essai

import android.app.Activity
import android.os.Bundle
import android.widget.TextView
import io.github.loicdelaunay.titanfox.TitanFoxApp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

/** Crée un compte sur le serveur donné et active l'optimisation réseau, comme le ferait l'utilisateur. */
class AccountActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val state = TextView(this).apply { text = "Compte en cours"; textSize = 28f; setPadding(60, 400, 60, 60) }
        setContentView(state)
        val model = (application as TitanFoxApp).model
        CoroutineScope(Dispatchers.Main).launch {
            val done = model.sync.register(intent.dataString.orEmpty(), "essai@exemple.fr", "mot de passe d'essai", "")
            model.settings.update { it.copy(optimize = true) }
            state.text = done.fold({ "Compte prêt" }, { "Compte refusé : ${it.message}" })
        }
    }
}
