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

/**
 * Keeps long work alive while the app is in the background: downloads and
 * installs (type dataSync) and running terminals (type specialUse). Its
 * notification says what is running, with a progress bar when the size is
 * known. A partial wake lock keeps the CPU running with the screen off.
 */
public final class PocketDevService extends Service {
    private static final String CHANNEL = "work";
    private static final int NOTIFICATION_ID = 1;
    private static final String EXTRA_TITLE = "title";
    private static final String EXTRA_TEXT = "text";
    private static final String EXTRA_PERMILLE = "permille";
    private static final String EXTRA_TRANSFER = "transfer";
    /** A long build or install; renewed by every update. */
    private static final long WAKE_LOCK_MS = 6L * 60 * 60 * 1000;

    /** The running service, so updates need not start it again. */
    private static volatile PocketDevService running;

    private PowerManager.WakeLock wakeLock;

    /** Starts the service, or updates its notification if it runs. */
    static void show(Context app, String title, String text, int permille, boolean transfer) {
        PocketDevService service = running;
        if (service != null) {
            service.update(title, text, permille, transfer);
            return;
        }
        Intent i = new Intent(app, PocketDevService.class);
        i.putExtra(EXTRA_TITLE, title);
        i.putExtra(EXTRA_TEXT, text);
        i.putExtra(EXTRA_PERMILLE, permille);
        i.putExtra(EXTRA_TRANSFER, transfer);
        app.startForegroundService(i);
    }

    static void stop(Context app) {
        PocketDevService service = running;
        if (service != null) {
            service.finish();
        } else {
            app.stopService(new Intent(app, PocketDevService.class));
        }
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        running = this;
        String title = "PocketDev Studio";
        String text = "";
        int permille = -1;
        boolean transfer = false;
        if (intent != null) {
            String t = intent.getStringExtra(EXTRA_TITLE);
            if (t != null) {
                title = t;
            }
            String x = intent.getStringExtra(EXTRA_TEXT);
            if (x != null) {
                text = x;
            }
            permille = intent.getIntExtra(EXTRA_PERMILLE, -1);
            transfer = intent.getBooleanExtra(EXTRA_TRANSFER, false);
        }
        Notification n = build(title, text, permille, transfer);
        if (Build.VERSION.SDK_INT >= 29) {
            startForeground(NOTIFICATION_ID, n, type(transfer));
        } else {
            startForeground(NOTIFICATION_ID, n);
        }
        holdWakeLock();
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
        stopForeground(Service.STOP_FOREGROUND_REMOVE);
        stopSelf();
    }

    @Override
    public void onDestroy() {
        running = null;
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
