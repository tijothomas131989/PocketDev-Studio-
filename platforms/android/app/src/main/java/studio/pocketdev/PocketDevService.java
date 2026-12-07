package studio.pocketdev;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;
import android.os.PowerManager;
import android.util.Log;

/**
 * Keeps long work alive while the app is in the background: downloads and
 * installs (type dataSync) and running terminals (type specialUse). Its
 * notification says what is running, with a progress bar when the size is
 * known. A partial wake lock keeps the CPU running with the screen off.
 */
public final class PocketDevService extends Service {
    private static final String CHANNEL = "work";
    private static final int NOTIFICATION_ID = 1;
    private static final String TAG = "PocketDev";
    /** A long build or install; renewed by every update. */
    private static final long WAKE_LOCK_MS = 6L * 60 * 60 * 1000;

    // All the state below is touched on the main thread only (setWork posts
    // there), so a start, an update and a stop cannot race.

    /** The running service, so updates need not start it again. */
    private static PocketDevService running;
    /** startForegroundService was called and onStartCommand has not run yet. */
    private static boolean starting;
    /** A stop came while starting: honoured once the service is in front. */
    private static boolean stopWhenStarted;
    /** The latest notice, shown when the service starts. */
    private static String lastTitle = "PocketDev Studio";
    private static String lastText = "";
    private static int lastPermille = -1;
    private static boolean lastTransfer;

    private PowerManager.WakeLock wakeLock;

    /** Starts the service, or updates its notification if it runs. Main thread. */
    static void show(Context app, String title, String text, int permille, boolean transfer) {
        lastTitle = title;
        lastText = text;
        lastPermille = permille;
        lastTransfer = transfer;
        stopWhenStarted = false;
        if (running != null) {
            running.update(title, text, permille, transfer);
            return;
        }
        if (starting) {
            return; // onStartCommand shows the latest notice
        }
        // Android 12+ refuses this from the background (the caller logs it).
        app.startForegroundService(new Intent(app, PocketDevService.class));
        starting = true;
    }

    /** Stops the service. Main thread. */
    static void stop(Context app) {
        if (running != null) {
            running.finish();
        } else if (starting) {
            // Stopping before startForeground would crash the app
            // ("did not then call startForeground"): stop once started.
            stopWhenStarted = true;
        }
    }

    @Override
    public void onCreate() {
        super.onCreate();
        running = this;
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        running = this;
        starting = false;
        Notification n = build(lastTitle, lastText, lastPermille, lastTransfer);
        try {
            if (Build.VERSION.SDK_INT >= 29) {
                startForeground(NOTIFICATION_ID, n, type(lastTransfer));
            } else {
                startForeground(NOTIFICATION_ID, n);
            }
        } catch (RuntimeException e) {
            // Refused (from the background, or a type the system will not
            // allow): run without it rather than take the app down.
            Log.w(TAG, "startForeground refused: " + e);
            stopWhenStarted = false;
            stopSelf();
            return START_NOT_STICKY;
        }
        holdWakeLock();
        if (stopWhenStarted) {
            stopWhenStarted = false;
            finish();
        }
        // Restarted by the system without its intent: it has nothing to show.
        return START_NOT_STICKY;
    }

    private static int type(boolean transfer) {
        if (Build.VERSION.SDK_INT >= 34) {
            return transfer
                    ? ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC
                    : ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE;
        }
        return ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC;
    }

    void update(String title, String text, int permille, boolean transfer) {
        Notification n = build(title, text, permille, transfer);
        boolean shown = false;
        if (Build.VERSION.SDK_INT >= 29) {
            // The type may change (an install ends, terminals still run).
            // Android 12+ can refuse that from the background: then only
            // the notification changes.
            try {
                startForeground(NOTIFICATION_ID, n, type(transfer));
                shown = true;
            } catch (RuntimeException e) {
                shown = false;
            }
        }
        if (!shown) {
            NotificationManager nm = getSystemService(NotificationManager.class);
            if (nm != null) {
                nm.notify(NOTIFICATION_ID, n);
            }
        }
        holdWakeLock();
    }

    private Notification build(String title, String text, int permille, boolean transfer) {
        // minSdk is 26: notification channels always exist.
        NotificationManager nm = getSystemService(NotificationManager.class);
        if (nm != null && nm.getNotificationChannel(CHANNEL) == null) {
            NotificationChannel ch =
                    new NotificationChannel(
                            CHANNEL, "Downloads and running work", NotificationManager.IMPORTANCE_LOW);
            ch.setDescription("Installs, set-ups and terminals that keep running in the background");
            nm.createNotificationChannel(ch);
        }
        Notification.Builder b = new Notification.Builder(this, CHANNEL);
        b.setContentTitle(title)
                .setContentText(text)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setSmallIcon(
                        transfer
                                ? android.R.drawable.stat_sys_download
                                : android.R.drawable.ic_menu_manage);
        if (transfer) {
            b.setProgress(1000, Math.max(permille, 0), permille < 0);
        }
        Intent open = getPackageManager().getLaunchIntentForPackage(getPackageName());
        if (open != null) {
            int flags = PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE;
            b.setContentIntent(PendingIntent.getActivity(this, 0, open, flags));
        }
        return b.build();
    }

    private void holdWakeLock() {
        if (wakeLock == null) {
            PowerManager pm = (PowerManager) getSystemService(Context.POWER_SERVICE);
            if (pm == null) {
                return;
            }
            wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "PocketDev:work");
            wakeLock.setReferenceCounted(false);
        }
        wakeLock.acquire(WAKE_LOCK_MS);
    }

    void finish() {
        try {
            stopForeground(Service.STOP_FOREGROUND_REMOVE);
        } catch (RuntimeException e) {
            Log.w(TAG, "stopForeground: " + e);
        }
        stopSelf();
        running = null;
    }

    @Override
    public void onDestroy() {
        if (running == this) {
            running = null;
        }
        if (wakeLock != null && wakeLock.isHeld()) {
            wakeLock.release();
        }
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
