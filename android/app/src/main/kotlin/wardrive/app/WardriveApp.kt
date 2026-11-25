package wardrive.app

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import wardrive.core.installBouncyCastle

class WardriveApp : Application() {
    override fun onCreate() {
        super.onCreate()
        installBouncyCastle()
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, "Logging", NotificationManager.IMPORTANCE_LOW),
        )
    }

    companion object {
        const val CHANNEL = "logging"
    }
}
