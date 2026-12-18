package io.github.kuba25x.upscalecompare;

import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.ImageDecoder;
import android.graphics.Matrix;
import android.os.Build;
import android.util.Base64;
import androidx.exifinterface.media.ExifInterface;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;

final class OriginalThumbnail {
  static final int MAX_EDGE = 128;
  private static final int MAX_PNG_BYTES = 72 * 1024;

  private OriginalThumbnail() {}

  static int sampleSize(int longestEdge) {
    int sample = 1;
    // BitmapFactory rounds inSampleSize down to a power of two. Keep the sampled bitmap
    // within 256 x 256 before scaling, even for UHD originals.
    while (longestEdge > 2 * MAX_EDGE * sample) sample *= 2;
    return sample;
  }

  static String create(File file) throws IOException {
    OriginalFormat.Probe probe = OriginalFormat.inspectFile(file);
    String mime = probe.mimeType();

    // TIFF and JXL are decoded lazily in the WebView; skip native BitmapFactory/ImageDecoder.
    if ("image/tiff".equals(mime) || "image/jxl".equals(mime)) {
      return null;
    }

    // For HEIC/HEIF/AVIF on API 28+, ImageDecoder natively handles container irot/imir/EXIF
    // orientation without double-rotating phone photos.
    if (Build.VERSION.SDK_INT >= 28
        && ("image/heic".equals(mime) || "image/heif".equals(mime) || "image/avif".equals(mime))) {
      String decoded = createWithImageDecoder(file);
      if (decoded != null) return decoded;
    }

    return createWithBitmapFactory(file);
  }

  private static String createWithImageDecoder(File file) {
    if (Build.VERSION.SDK_INT < 28) return null;
    Bitmap bitmap = null;
    try {
      ImageDecoder.Source source = ImageDecoder.createSource(file);
      bitmap =
          ImageDecoder.decodeBitmap(
              source,
              (decoder, info, src) -> {
                decoder.setAllocator(ImageDecoder.ALLOCATOR_SOFTWARE);
                int w = info.getSize().getWidth();
                int h = info.getSize().getHeight();
                int edge = Math.max(w, h);
                if (edge > MAX_EDGE) {
                  int scaledW = Math.max(1, Math.round(w * (float) MAX_EDGE / edge));
                  int scaledH = Math.max(1, Math.round(h * (float) MAX_EDGE / edge));
                  decoder.setTargetSize(scaledW, scaledH);
                }
              });
      return compressPngDataUrl(bitmap);
    } catch (IOException | RuntimeException | OutOfMemoryError ignored) {
      return null;
    } finally {
      if (bitmap != null) bitmap.recycle();
    }
  }

  private static String createWithBitmapFactory(File file) throws IOException {
    String path = file.getPath();
    BitmapFactory.Options options = new BitmapFactory.Options();
    options.inJustDecodeBounds = true;
    BitmapFactory.decodeFile(path, options);
    if (options.outWidth <= 0 || options.outHeight <= 0) return null;
    OriginalPolicy.dimensions(options.outWidth, options.outHeight);
    options.inSampleSize = sampleSize(Math.max(options.outWidth, options.outHeight));
    options.inJustDecodeBounds = false;
    options.inPreferredConfig = Bitmap.Config.ARGB_8888;
    options.inScaled = false;

    Bitmap sampled = BitmapFactory.decodeFile(path, options);
    if (sampled == null) return null;
    Bitmap scaled = sampled;
    Bitmap oriented = sampled;
    try {
      int width = sampled.getWidth();
      int height = sampled.getHeight();
      int edge = Math.max(width, height);
      if (edge > MAX_EDGE) {
        int scaledWidth = Math.max(1, Math.round(width * (float) MAX_EDGE / edge));
        int scaledHeight = Math.max(1, Math.round(height * (float) MAX_EDGE / edge));
        scaled = Bitmap.createScaledBitmap(sampled, scaledWidth, scaledHeight, true);
      }
      Matrix transform = new Matrix();
      try {
        ExifInterface exif = new ExifInterface(path);
        if (exif.isFlipped()) transform.setScale(-1, 1);
        transform.postRotate(exif.getRotationDegrees());
      } catch (IOException | RuntimeException ignored) {
        // BMP and other non-EXIF formats simply render unrotated.
      }
      oriented =
          Bitmap.createBitmap(scaled, 0, 0, scaled.getWidth(), scaled.getHeight(), transform, true);
      return compressPngDataUrl(oriented);
    } finally {
      if (oriented != scaled && oriented != sampled) oriented.recycle();
      if (scaled != sampled) scaled.recycle();
      sampled.recycle();
    }
  }

  private static String compressPngDataUrl(Bitmap bitmap) {
    if (bitmap == null) return null;
    ByteArrayOutputStream png = new ByteArrayOutputStream();
    if (!bitmap.compress(Bitmap.CompressFormat.PNG, 100, png) || png.size() > MAX_PNG_BYTES)
      return null;
    return "data:image/png;base64," + Base64.encodeToString(png.toByteArray(), Base64.NO_WRAP);
  }
}
