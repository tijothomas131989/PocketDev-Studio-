package studio.pocketdev;

import android.Manifest;
import android.app.Activity;
import android.app.ActivityManager;
import android.app.ApplicationExitInfo;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.os.PowerManager;
import android.provider.Settings;
import android.util.Log;
import android.view.HapticFeedbackConstants;
import android.view.View;
import android.view.WindowManager;
import java.io.IOException;
import java.io.InputStream;
import java.util.List;

/**
 * What the Rust app asks of Android that needs Java: permission states, the
 * system dialogs and settings pages that change them, and the foreground
 * service. Rust calls these static methods over JNI
 * (crates/platform/pd-platform-android/src/device.rs): the states and the
 * service with the app's context, the requests with the NativeActivity.
 *
 * Kinds and states are the Rust enums' order (pd_ports::PermissionKind and
 * PermissionState); keep them in step.
 */
public final class PocketDevBridge {
    private static final String TAG = "PocketDev";

    // pd_ports::PermissionKind, in PermissionKind::ALL order.
    static final int NOTIFICATIONS = 0;
    static final int BATTERY = 1;
    static final int BACKGROUND = 2;
    static final int CHILD_PROCESSES = 3;

    // pd_ports::PermissionState.
    static final int GRANTED = 0;
    static final int DENIED = 1;
    static final int NOT_NEEDED = 2;
    static final int UNKNOWN = 3;

    private static final int REQUEST_NOTIFICATIONS = 7301;

    private static final Handler MAIN = new Handler(Looper.getMainLooper());

    /** Asked for notifications once in this process: the dialog may not show again. */
    private static volatile boolean askedNotifications;

    private PocketDevBridge() {}

    /**
     * One state per kind, in kind order. {@code context} is the app's
     * context (the Application, as Rust's ndk-context holds it).
     */
    public static int[] permissionStates(Context context) {
        return new int[] {
            notifications(context), battery(context), background(context), childProcesses(),
        };
    }

    private static int notifications(Context c) {
        if (Build.VERSION.SDK_INT < 33) {
            return NOT_NEEDED;
        }
        return c.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                        == PackageManager.PERMISSION_GRANTED
                ? GRANTED
                : DENIED;
    }

    private static int battery(Context c) {
        PowerManager pm = (PowerManager) c.getSystemService(Context.POWER_SERVICE);
        if (pm == null) {
            return UNKNOWN;
        }
        return pm.isIgnoringBatteryOptimizations(c.getPackageName()) ? GRANTED : DENIED;
    }

    private static int background(Context c) {
        if (Build.VERSION.SDK_INT < 28) {
            return NOT_NEEDED;
        }
        ActivityManager am = (ActivityManager) c.getSystemService(Context.ACTIVITY_SERVICE);
        if (am == null) {
            return UNKNOWN;
        }
        return am.isBackgroundRestricted() ? DENIED : GRANTED;
    }

    /**
     * Android 14 added a developer option that lifts the limit on an app's
     * child processes. No API reads it, so it is "unknown" there.
     */
    private static int childProcesses() {
        return Build.VERSION.SDK_INT >= 34 ? UNKNOWN : NOT_NEEDED;
    }

    /**
     * Back on Home: the app goes to the background, as Home would, instead
     * of closing; terminals and installs keep running.
     */
    public static void moveToBack(final Activity activity) {
        MAIN.post(
                new Runnable() {
                    @Override
                    public void run() {
                        activity.moveTaskToBack(true);
                    }
                });
    }

    /** A short tap on a terminal key, when the user turned haptics on. */
    public static void haptic(final Activity activity) {
        MAIN.post(
                new Runnable() {
                    @Override
                    public void run() {
                        View view = activity.getWindow().getDecorView();
                        view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP);
                    }
                });
    }

    /** Keeps the screen on while a terminal is in front, when asked to. */
    public static void keepScreenOn(final Activity activity, final boolean on) {
        MAIN.post(
                new Runnable() {
                    @Override
                    public void run() {
                        if (on) {
                            activity.getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
                        } else {
                            activity.getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
                        }
                    }
                });
    }

    /**
     * Opens the system's file picker; the chosen file is copied into
     * {@code dir} (see PickerActivity), where Rust picks it up.
     */
    public static void pickFile(final Activity activity, final String dir) {
        MAIN.post(
                new Runnable() {
                    @Override
                    public void run() {
                        Intent intent = new Intent(activity, PickerActivity.class);
                        intent.putExtra(PickerActivity.EXTRA_DIR, dir);
                        try {
                            activity.startActivity(intent);
                        } catch (RuntimeException e) {
                            Log.w(TAG, "file picker: " + e);
                        }
                    }
                });
    }

    /**
     * Why the app's last process ended, when it crashed, was killed for not
     * answering, or failed to start; "" otherwise or before Android 11. The
     * app logs it at start, so a crash on a phone shows in Diagnostics.
     */
    public static String lastExit(Context c) {
        if (Build.VERSION.SDK_INT < 30) {
            return "";
        }
        ActivityManager am = (ActivityManager) c.getSystemService(Context.ACTIVITY_SERVICE);
        if (am == null) {
            return "";
        }
        List<ApplicationExitInfo> exits =
                am.getHistoricalProcessExitReasons(c.getPackageName(), 0, 1);
        if (exits == null || exits.isEmpty()) {
            return "";
        }
        ApplicationExitInfo e = exits.get(0);
        String kind;
        switch (e.getReason()) {
            case ApplicationExitInfo.REASON_CRASH:
                kind = "Java crash";
                break;
            case ApplicationExitInfo.REASON_CRASH_NATIVE:
                kind = "native crash";
                break;
            case ApplicationExitInfo.REASON_ANR:
                kind = "not responding";
                break;
            case ApplicationExitInfo.REASON_INITIALIZATION_FAILURE:
                kind = "failed to start";
                break;
            default:
                return "";
        }
        StringBuilder out = new StringBuilder(kind);
        out.append(" at ").append(e.getTimestamp()).append(" ms");
        if (e.getDescription() != null) {
            out.append(": ").append(e.getDescription());
        }
        String trace = readable(e);
        if (!trace.isEmpty()) {
            out.append(" | ").append(trace);
        }
        return out.length() > 3000 ? out.substring(0, 3000) : out.toString();
    }

    /**
     * The readable text of the exit's trace (an ANR's thread dump, or a
     * native crash's tombstone, whose abort message is plain text inside
     * it): runs of printable characters, at most 2000 of them.
     */
    private static String readable(ApplicationExitInfo e) {
        StringBuilder out = new StringBuilder();
        try (InputStream in = e.getTraceInputStream()) {
            if (in == null) {
                return "";
            }
            byte[] buf = new byte[64 * 1024];
            int n = in.read(buf);
            StringBuilder run = new StringBuilder();
            for (int i = 0; i < n && out.length() < 2000; i++) {
                int b = buf[i] & 0xff;
                if (b >= 0x20 && b < 0x7f) {
                    run.append((char) b);
                } else {
                    if (run.length() >= 16) {
                        out.append(run).append(" / ");
                    }
                    run.setLength(0);
                }
            }
        } catch (IOException | RuntimeException x) {
            return "";
        }
        return out.length() > 2000 ? out.substring(0, 2000) : out.toString();
    }

    /**
     * Opens the system's dialog for a kind, or the settings page where the
     * user changes it. Runs on the UI thread; returns at once.
     */
    public static void requestPermission(final Activity activity, final int kind) {
        activity.runOnUiThread(
                new Runnable() {
                    @Override
                    public void run() {
                        try {
                            request(activity, kind);
                        } catch (RuntimeException e) {
                            Log.w(TAG, "request " + kind + " failed", e);
                        }
                    }
                });
    }

    private static void request(Activity activity, int kind) {
        String pkg = activity.getPackageName();
        switch (kind) {
            case NOTIFICATIONS:
                if (Build.VERSION.SDK_INT >= 33 && !askedNotifications) {
                    askedNotifications = true;
                    activity.requestPermissions(
                            new String[] {Manifest.permission.POST_NOTIFICATIONS},
                            REQUEST_NOTIFICATIONS);
                } else {
                    // Asked before (Android stops showing the dialog after
                    // two refusals): the app's notification settings.
                    Intent i = new Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS);
                    i.putExtra(Settings.EXTRA_APP_PACKAGE, pkg);
                    start(activity, i, appDetails(pkg));
                }
                break;
            case BATTERY:
                // The one-tap "Allow" dialog; the list of apps if it is refused.
                Intent ask = new Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS);
                ask.setData(Uri.parse("package:" + pkg));
                start(activity, ask, new Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS));
                break;
            case BACKGROUND:
                // "Background usage" is on the app's own page.
                start(activity, appDetails(pkg), null);
                break;
            case CHILD_PROCESSES:
                start(
                        activity,
                        new Intent(Settings.ACTION_APPLICATION_DEVELOPMENT_SETTINGS),
                        new Intent(Settings.ACTION_DEVICE_INFO_SETTINGS));
                break;
            default:
                Log.w(TAG, "unknown permission kind " + kind);
        }
    }

    private static Intent appDetails(String pkg) {
        Intent i = new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS);
        i.setData(Uri.parse("package:" + pkg));
        return i;
    }

    private static void start(Activity activity, Intent first, Intent fallback) {
        try {
            activity.startActivity(first);
        } catch (RuntimeException e) {
            if (fallback == null) {
                throw e;
            }
            Log.i(TAG, "falling back from " + first.getAction(), e);
            activity.startActivity(fallback);
        }
    }

    /**
     * Starts, updates or stops the foreground service. {@code permille} is
     * -1 when the progress is unknown; {@code transfer} is a download or
     * install rather than running terminals.
     */
    public static void setWork(
            Context context,
            final boolean active,
            final String title,
            final String text,
            final int permille,
            final boolean transfer) {
        final Context app = context.getApplicationContext();
        // Rust calls from its worker threads; the service's state lives on
        // the main thread, where its own callbacks run.
        MAIN.post(
                new Runnable() {
                    @Override
                    public void run() {
                        try {
                            if (active) {
                                PocketDevService.show(app, title, text, permille, transfer);
                            } else {
                                PocketDevService.stop(app);
                            }
                        } catch (RuntimeException e) {
                            // Android 12+ refuses to start one from the
                            // background; the next update while the app is
                            // in front starts it.
                            Log.w(TAG, "foreground service: " + e);
                        }
                    }
                });
    }
}
