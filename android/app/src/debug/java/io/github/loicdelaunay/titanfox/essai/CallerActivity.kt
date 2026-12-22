package io.github.loicdelaunay.titanfox.essai

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.Gravity
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView

/** Fausse application, dans sa propre tâche, qui ouvre un lien dans TitanFox des deux façons possibles. */
class CallerActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val link = intent.dataString.orEmpty()
        val open = Intent(Intent.ACTION_VIEW, Uri.parse(link)).setPackage(packageName)
        fun button(label: String, onClick: () -> Unit) = Button(this).apply { text = label; setOnClickListener { onClick() } }
        setContentView(
            LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                gravity = Gravity.CENTER
                addView(TextView(context).apply { text = "Autre application" })
                addView(button("Ouvrir simplement") { startActivity(open) })
                @Suppress("DEPRECATION")
                addView(button("Ouvrir et attendre") { startActivityForResult(open, 1) })
            },
        )
    }
}
