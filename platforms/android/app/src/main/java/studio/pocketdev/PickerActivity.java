package studio.pocketdev;

import android.app.Activity;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.provider.OpenableColumns;
import android.util.Log;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;

/**
 * Shows Android's document picker for "Import script" and copies the chosen
 * file into the folder Rust watches (PocketDevBridge.pickFile). The copy is
 * written as name.part and renamed when complete, so Rust never reads half a
 * file. Files over the script limit are cut one byte past it, so Rust can
 * tell the user the file is too large.
 */
public final class PickerActivity extends Activity {
    static final String EXTRA_DIR = "studio.pocketdev.PICK_DIR";

    private static final String TAG = "PocketDev";
    private static final int REQUEST_PICK = 7302;
    /** pd_app::terminal::MAX_SCRIPT_BYTES, plus one. */
    private static final int LIMIT = 100 * 1024 + 1;

    private String dir;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        dir = getIntent().getStringExtra(EXTRA_DIR);
        if (state != null) {
            return; // recreated while the picker is showing
        }
        Intent pick = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        pick.addCategory(Intent.CATEGORY_OPENABLE);
        pick.setType("*/*");
        try {
            startActivityForResult(pick, REQUEST_PICK);
        } catch (RuntimeException e) {
            Log.w(TAG, "no document picker: " + e);
            finish();
        }
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        if (request == REQUEST_PICK && result == RESULT_OK && data != null && data.getData() != null && dir != null) {
            copy(data.getData());
        }
        finish();
    }

    private void copy(Uri uri) {
        String name = displayName(uri);
        File folder = new File(dir);
        if (!folder.isDirectory() && !folder.mkdirs()) {
            Log.w(TAG, "picker: cannot create " + folder);
            return;
        }
        File part = new File(folder, name + ".part");
        File done = new File(folder, name);
        byte[] buffer = new byte[8192];
        int total = 0;
        try (InputStream in = getContentResolver().openInputStream(uri);
                OutputStream out = new FileOutputStream(part)) {
            if (in == null) {
                return;
            }
            int n;
            while (total < LIMIT && (n = in.read(buffer, 0, Math.min(buffer.length, LIMIT - total))) > 0) {
                out.write(buffer, 0, n);
                total += n;
            }
        } catch (IOException | RuntimeException e) {
            Log.w(TAG, "picker copy: " + e);
            if (!part.delete()) {
                Log.w(TAG, "picker: cannot delete " + part);
            }
            return;
        }
        if (!part.renameTo(done)) {
            Log.w(TAG, "picker: cannot rename " + part);
        }
    }

    /** The file's own name, made safe for a single path component. */
    private String displayName(Uri uri) {
        String name = null;
        try (Cursor c = getContentResolver().query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                name = c.getString(0);
            }
        } catch (RuntimeException e) {
            Log.w(TAG, "picker name: " + e);
        }
        if (name == null || name.isEmpty()) {
            name = "script.sh";
        }
        name = name.replace('/', '_').replace('\\', '_');
        if (name.startsWith(".")) {
            name = "_" + name;
        }
        return name.length() > 100 ? name.substring(name.length() - 100) : name;
    }
}
