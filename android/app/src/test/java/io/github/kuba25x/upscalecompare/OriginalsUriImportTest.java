package io.github.kuba25x.upscalecompare;

import static org.junit.Assert.*;

import android.content.*;
import android.database.*;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import androidx.activity.result.ActivityResult;
import com.getcapacitor.JSObject;
import java.io.*;
import java.lang.reflect.*;
import java.nio.file.Files;
import java.security.MessageDigest;
import java.util.*;
import org.json.*;
import org.junit.*;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.GraphicsMode;
import org.robolectric.shadows.ShadowContentResolver;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 33)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
public class OriginalsUriImportTest {
  static class Plugin extends OriginalsPlugin {
    @Override
    public Context getContext() {
      return RuntimeEnvironment.getApplication();
    }
  }

  static class Provider extends ContentProvider {
    File png;
    File gif;
    int opens;

    @Override
    public boolean onCreate() {
      return true;
    }

    private File file(Uri uri) throws FileNotFoundException {
      if (uri.getLastPathSegment().equals("offline"))
        throw new FileNotFoundException("Cloud image is not available offline.");
      return uri.getLastPathSegment().equals("gif") ? gif : png;
    }

    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
      opens++;
      return ParcelFileDescriptor.open(file(uri), ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override
    public Cursor query(
        Uri uri, String[] projection, String selection, String[] args, String sort) {
      MatrixCursor cursor =
          new MatrixCursor(new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE});
      cursor.addRow(new Object[] {"Original.png", png.length()});
      return cursor;
    }

    @Override
    public String getType(Uri uri) {
      return "image/png";
    }

    @Override
    public Uri insert(Uri uri, ContentValues values) {
      throw new UnsupportedOperationException();
    }

    @Override
    public int delete(Uri uri, String s, String[] a) {
      throw new UnsupportedOperationException();
    }

    @Override
    public int update(Uri uri, ContentValues v, String s, String[] a) {
      throw new UnsupportedOperationException();
    }
  }

  Plugin plugin;
  Provider provider;
  File root;
  byte[] bytes;

  @Before
  public void setup() throws Exception {
    Context context = RuntimeEnvironment.getApplication();
    provider = new Provider();
    var info = new android.content.pm.ProviderInfo();
    info.authority = "original-test";
    provider.attachInfo(context, info);
    provider.png = new File(context.getCacheDir(), "fixture.png");
    provider.gif = new File(context.getCacheDir(), "unsupported.gif");
    try (InputStream png = getClass().getResourceAsStream("/picker.png");
        InputStream gif = getClass().getResourceAsStream("/unsupported.gif")) {
      byte[] buffer = new byte[1024];
      int count;
      try (OutputStream out = new FileOutputStream(provider.png)) {
        while ((count = png.read(buffer)) != -1) out.write(buffer, 0, count);
      }
      try (OutputStream out = new FileOutputStream(provider.gif)) {
        while ((count = gif.read(buffer)) != -1) out.write(buffer, 0, count);
      }
    }
    bytes = Files.readAllBytes(provider.png.toPath());
    ShadowContentResolver.registerProviderInternal("original-test", provider);
    root = new File(context.getNoBackupFilesDir(), "originals");
    root.mkdirs();
    // A previously committed comparison, which failed or cancelled imports must retain.
    JSONArray images = new JSONArray();
    for (int n = 1; n <= 2; n++) {
      String id = "00000000-0000-4000-8000-00000000000" + n;
      Files.write(new File(root, id).toPath(), bytes);
      images.put(
          new JSONObject()
              .put("id", id)
              .put("size", bytes.length)
              .put("width", 2)
              .put("height", 3));
    }
    JSONObject session =
        new JSONObject()
            .put("images", images)
            .put("config", new JSONObject().put("selected", new JSONArray("[0,1]")));
    Files.write(
        new File(context.getNoBackupFilesDir(), "comparison.json").toPath(),
        session.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
    plugin = new Plugin();
    plugin.load();
  }

  @After
  public void stop() {
    plugin.handleOnDestroy();
  }

  private OriginalsPickerLifecycleTest.Call pick(String... names) throws Exception {
    ClipData clip = ClipData.newRawUri("", Uri.parse("content://original-test/" + names[0]));
    for (int i = 1; i < names.length; i++)
      clip.addItem(new ClipData.Item(Uri.parse("content://original-test/" + names[i])));
    var call =
        new OriginalsPickerLifecycleTest.Call(
            "uri", new JSObject().put("minimum", 2).put("limit", 4).put("source", "photos"));
    Method callback =
        OriginalsPlugin.class.getDeclaredMethod(
            "picked", com.getcapacitor.PluginCall.class, ActivityResult.class);
    Intent data = new Intent();
    data.setClipData(clip);
    callback.setAccessible(true);
    callback.invoke(plugin, call, new ActivityResult(android.app.Activity.RESULT_OK, data));
    assertTrue(call.done.await(20, java.util.concurrent.TimeUnit.SECONDS));
    return call;
  }

  @Test
  public void successfulContentUriImportsPreserveExactBytesAndHash() throws Exception {
    var call = pick("first", "second");
    assertNull(call.error);
    JSONArray images = call.result.getJSONArray("images");
    assertEquals(2, images.length());
    for (int i = 0; i < images.length(); i++) {
      JSONObject image = images.getJSONObject(i);
      assertArrayEquals(bytes, Files.readAllBytes(new File(root, image.getString("id")).toPath()));
      assertEquals(2, image.getInt("width"));
      assertEquals(3, image.getInt("height"));
      StringBuilder hex = new StringBuilder();
      for (byte value : MessageDigest.getInstance("SHA-256").digest(bytes))
        hex.append(String.format("%02x", value & 255));
      assertEquals(hex.toString(), image.getString("sha256"));
    }
  }

  @Test
  public void tooFewAndTooManySelectionsOpenNoNativeStreams() throws Exception {
    assertTrue(pick("one").error.contains("at least 2"));
    assertTrue(pick("one", "two", "three", "four", "five").error.contains("no more than 4"));
    assertEquals(0, provider.opens);
    assertEquals(2, root.listFiles().length);
  }

  @Test
  public void unsupportedFormatAndCloudFailureRollBackPartialCopies() throws Exception {
    assertTrue(pick("valid", "gif").error.contains(OriginalFormat.UNSUPPORTED_FORMAT_MESSAGE));
    assertEquals(2, root.listFiles().length);
    assertNotNull(pick("valid", "offline").error);
    assertEquals(2, root.listFiles().length);
    for (File retained : root.listFiles())
      assertArrayEquals(bytes, Files.readAllBytes(retained.toPath()));
  }

  private JSONObject restore() throws Exception {
    var call = new OriginalsPickerLifecycleTest.Call("restore", new JSObject());
    plugin.restore(call);
    assertTrue(call.done.await(5, java.util.concurrent.TimeUnit.SECONDS));
    assertNull(call.error);
    return call.result.getJSONObject("session");
  }

  private OriginalsPickerLifecycleTest.Call save(JSONArray images, String draftId)
      throws Exception {
    return save(images, draftId, images.length() == 1 ? "[0,0]" : "[0,1]");
  }

  private OriginalsPickerLifecycleTest.Call save(
      JSONArray images, String draftId, String selectedJson) throws Exception {
    var session =
        new JSObject()
            .put("images", images)
            .put("config", new JSONObject().put("selected", new JSONArray(selectedJson)));
    var call =
        new OriginalsPickerLifecycleTest.Call(
            "save", new JSObject().put("session", session).put("draftId", draftId));
    plugin.save(call);
    assertTrue(call.done.await(5, java.util.concurrent.TimeUnit.SECONDS));
    return call;
  }

  private void recreatePlugin() {
    plugin.handleOnDestroy();
    plugin = new Plugin();
    plugin.load();
  }

  private String thumbnail(String id) throws Exception {
    var call = new OriginalsPickerLifecycleTest.Call("thumbnail", new JSObject().put("id", id));
    plugin.thumbnail(call);
    assertTrue(call.done.await(5, java.util.concurrent.TimeUnit.SECONDS));
    assertNull(call.error);
    return call.result.getString("dataUrl");
  }

  @Test
  public void previewsFollowPendingOriginalsReplacementDraftAndRestoration() throws Exception {
    JSONArray saved = restore().getJSONArray("images");
    String replaced = saved.getJSONObject(0).getString("id");
    JSONObject survivor = saved.getJSONObject(1);
    String survivorId = survivor.getString("id");
    String before = thumbnail(replaced);
    assertTrue(before.startsWith("data:image/png;base64,"));
    assertEquals(before, thumbnail(replaced));

    var picked = pick("third", "fourth");
    assertNull(picked.error);
    JSONArray pending = picked.result.getJSONArray("images");
    JSONObject replacement = pending.getJSONObject(0);
    String replacementId = replacement.getString("id");
    assertEquals(before, thumbnail(replacementId));
    // Commit only one of the additional originals and discard the rest of the import.
    assertNull(save(new JSONArray().put(replacement).put(survivor), null).error);
    String abandonedId = pending.getJSONObject(1).getString("id");
    var discard =
        new OriginalsPickerLifecycleTest.Call(
            "discard", new JSObject().put("ids", new JSONArray().put(abandonedId))) {
          @Override
          public void resolve() {
            resolve(new JSObject());
          }
        };
    plugin.discard(discard);
    assertTrue(discard.done.await(5, java.util.concurrent.TimeUnit.SECONDS));
    assertNull(discard.error);
    assertNull(thumbnail(abandonedId));
    assertNull(thumbnail(replaced));
    assertEquals(Set.of(replacementId, survivorId), Set.of(root.list()));

    recreatePlugin();
    assertEquals(before, thumbnail(replacementId));
    assertArrayEquals(bytes, Files.readAllBytes(new File(root, replacementId).toPath()));
    assertNull(save(new JSONArray(), survivorId).error);
    assertNull(thumbnail(replacementId));
    assertEquals(before, thumbnail(survivorId));
    assertNull(save(new JSONArray(), null).error);
    assertNull(thumbnail(survivorId));
    assertEquals(0, root.listFiles().length);
    assertArrayEquals(bytes, Files.readAllBytes(provider.png.toPath()));
  }

  @Test
  public void previewFailureDoesNotInvalidateRestoredSession() throws Exception {
    JSONArray images = restore().getJSONArray("images");
    String badId = images.getJSONObject(0).getString("id");
    String goodId = images.getJSONObject(1).getString("id");
    File original = new File(root, badId);
    byte[] undecodable = new byte[bytes.length];
    Files.write(original.toPath(), undecodable);
    assertNull(thumbnail(badId));
    assertNull(thumbnail("../comparison.json"));
    assertNotNull(thumbnail(goodId));
    assertEquals(2, restore().getJSONArray("images").length());
    assertArrayEquals(undecodable, Files.readAllBytes(original.toPath()));
  }

  @Test
  public void singleImageSessionPersistsAcrossRestartAndRejectsInvalidSelection() throws Exception {
    JSONArray originals = restore().getJSONArray("images");
    JSONObject survivor = originals.getJSONObject(1);
    String survivorId = survivor.getString("id");
    assertNotNull(save(new JSONArray().put(survivor), null, "[0,1]").error);
    assertEquals(2, root.listFiles().length);

    assertNull(save(new JSONArray().put(survivor), null, "[0,0]").error);
    recreatePlugin();
    assertEquals(1, restore().getJSONArray("images").length());
    assertEquals(Set.of(survivorId), Set.of(root.list()));
    assertArrayEquals(bytes, Files.readAllBytes(new File(root, survivorId).toPath()));

    var picked = pick("third", "fourth");
    assertNull(picked.error);
    JSONArray added = picked.result.getJSONArray("images");
    assertNull(save(added.put(survivor), null, "[0,1]").error);
    recreatePlugin();
    assertEquals(3, restore().getJSONArray("images").length());
    assertEquals(3, root.listFiles().length);

    assertNull(save(new JSONArray(), null).error);
    recreatePlugin();
    assertEquals(0, restore().getJSONArray("images").length());
    assertEquals(0, root.listFiles().length);
    assertArrayEquals(bytes, Files.readAllBytes(provider.png.toPath()));
  }

  @Test
  public void recreatingActivitySweepsAnUncommittedDraftWithoutDeletingTheSource() throws Exception {
    JSONArray originals = restore().getJSONArray("images");
    String survivor = originals.getJSONObject(0).getString("id");
    assertNull(save(new JSONArray(), survivor).error);
    assertEquals(Set.of(survivor), Set.of(root.list()));
    recreatePlugin();
    assertEquals(0, restore().getJSONArray("images").length());
    assertEquals(0, root.listFiles().length);
    assertArrayEquals(bytes, Files.readAllBytes(provider.png.toPath()));
  }

  @Test
  public void storageCallsAfterDestroyRejectWithoutChangingCommittedOriginals() throws Exception {
    File journal = new File(plugin.getContext().getNoBackupFilesDir(), "comparison.json");
    byte[] committed = Files.readAllBytes(journal.toPath());
    plugin.handleOnDestroy();
    for (String method : new String[] {"restore", "paths", "thumbnail", "save", "discard"}) {
      var call = new OriginalsPickerLifecycleTest.Call("closed-" + method, new JSObject());
      OriginalsPlugin.class.getMethod(method, com.getcapacitor.PluginCall.class).invoke(plugin, call);
      assertTrue(call.done.await(5, java.util.concurrent.TimeUnit.SECONDS));
      assertTrue(call.error.contains("activity has closed"));
      assertNull(call.result);
    }
    assertArrayEquals(committed, Files.readAllBytes(journal.toPath()));
    assertEquals(0, provider.opens);
    assertEquals(2, root.listFiles().length);
    for (File retained : root.listFiles())
      assertArrayEquals(bytes, Files.readAllBytes(retained.toPath()));
  }

  @Test
  public void pickerResultAfterDestroyRejectsBeforeOpeningStreams() throws Exception {
    File journal = new File(plugin.getContext().getNoBackupFilesDir(), "comparison.json");
    byte[] committed = Files.readAllBytes(journal.toPath());
    plugin.handleOnDestroy();
    assertTrue(pick("first", "second").error.contains("activity has closed"));
    assertEquals(0, provider.opens);
    assertEquals(2, root.listFiles().length);
    assertArrayEquals(committed, Files.readAllBytes(journal.toPath()));
    for (File retained : root.listFiles())
      assertArrayEquals(bytes, Files.readAllBytes(retained.toPath()));
  }

}
