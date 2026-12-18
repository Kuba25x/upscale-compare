package io.github.kuba25x.upscalecompare;

import android.graphics.BitmapFactory;
import androidx.exifinterface.media.ExifInterface;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.RandomAccessFile;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * Magic-byte format detection and container-header dimension/orientation inspection
 * for all local formats supported on Android APK:
 * PNG, JPEG, WebP, AVIF, BMP, TIFF, HEIC, HEIF, and JXL.
 */
final class OriginalFormat {
  static final String[] SUPPORTED_SAF_MIME_TYPES = {
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/avif",
    "image/bmp",
    "image/x-ms-bmp",
    "image/tiff",
    "image/heic",
    "image/heif",
    "image/jxl",
  };

  static final String UNSUPPORTED_FORMAT_MESSAGE =
      "Choose PNG, JPEG, WebP, AVIF, BMP, TIFF, HEIC, HEIF, or JXL images.";

  record Probe(String mimeType, int width, int height) {}

  private OriginalFormat() {}

  static String detectMime(InputStream in) throws IOException {
    byte[] header = new byte[64];
    int total = 0;
    while (total < header.length) {
      int n = in.read(header, total, header.length - total);
      if (n == -1) break;
      total += n;
    }
    return detectMime(header, total);
  }

  static String detectMime(byte[] header, int len) {
    if (len < 2) return null;

    // PNG: 89 50 4E 47 0D 0A 1A 0A
    if (len >= 8
        && (header[0] & 0xff) == 0x89
        && header[1] == 0x50
        && header[2] == 0x4e
        && header[3] == 0x47
        && header[4] == 0x0d
        && header[5] == 0x0a
        && header[6] == 0x1a
        && header[7] == 0x0a) {
      return "image/png";
    }

    // JPEG: FF D8 FF
    if (len >= 3
        && (header[0] & 0xff) == 0xff
        && (header[1] & 0xff) == 0xd8
        && (header[2] & 0xff) == 0xff) {
      return "image/jpeg";
    }

    // WebP: RIFF....WEBP
    if (len >= 12
        && ascii(header, 0, 4).equals("RIFF")
        && ascii(header, 8, 4).equals("WEBP")) {
      return "image/webp";
    }

    // JXL ISO-BMFF container: 00 00 00 0C 4A 58 4C 20 0D 0A 87 0A
    if (len >= 12
        && header[0] == 0x00
        && header[1] == 0x00
        && header[2] == 0x00
        && header[3] == 0x0c
        && header[4] == 0x4a
        && header[5] == 0x58
        && header[6] == 0x4c
        && header[7] == 0x20
        && header[8] == 0x0d
        && header[9] == 0x0a
        && (header[10] & 0xff) == 0x87
        && header[11] == 0x0a) {
      return "image/jxl";
    }

    // JXL naked codestream: FF 0A
    if ((header[0] & 0xff) == 0xff && (header[1] & 0xff) == 0x0a) {
      return "image/jxl";
    }

    // BMP: 'BM' + valid DIB header size
    if (len >= 18 && header[0] == 0x42 && header[1] == 0x4d) {
      int dibSize = readU32LE(header, 14);
      if (dibSize == 12
          || dibSize == 40
          || dibSize == 52
          || dibSize == 56
          || dibSize == 64
          || dibSize == 108
          || dibSize == 124) {
        return "image/bmp";
      }
    }

    // Classic TIFF: II\x2A\x00 or MM\x00\x2A
    if (len >= 4
        && ((header[0] == 0x49 && header[1] == 0x49 && header[2] == 0x2a && header[3] == 0x00)
            || (header[0] == 0x4d
                && header[1] == 0x4d
                && header[2] == 0x00
                && header[3] == 0x2a))) {
      return "image/tiff";
    }

    return detectIsobmffMime(header, len);
  }

  private static String detectIsobmffMime(byte[] header, int len) {
    if (len < 12 || !ascii(header, 4, 4).equals("ftyp")) return null;
    long boxSize = readU32BE(header, 0);
    int end = boxSize >= 12 ? (int) Math.min(boxSize, len) : len;
    boolean hasAvif = false;
    boolean hasHeic = false;
    boolean hasHeif = false;

    String[] brands = new String[1 + Math.max(0, (end - 16) / 4)];
    brands[0] = ascii(header, 8, 4);
    for (int i = 1, off = 16; off + 4 <= end; i++, off += 4) {
      brands[i] = ascii(header, off, 4);
    }
    for (String brand : brands) {
      switch (brand) {
        case "avif":
        case "avis":
          hasAvif = true;
          break;
        case "heic":
        case "heix":
        case "hevc":
        case "hevx":
        case "heim":
        case "heis":
        case "hevm":
        case "hevs":
          hasHeic = true;
          break;
        case "mif1":
        case "msf1":
        case "heif":
          hasHeif = true;
          break;
        default:
          break;
      }
    }
    if (hasAvif) return "image/avif";
    if (hasHeic) return "image/heic";
    if (hasHeif) return "image/heif";
    return null;
  }

  static Probe inspectFile(File file) throws IOException {
    byte[] header = new byte[64];
    int len;
    try (RandomAccessFile raf = new RandomAccessFile(file, "r")) {
      len = raf.read(header);
    }
    if (len <= 0) throw new IOException("The selected file is empty.");
    String mime = detectMime(header, len);
    if (mime == null) throw new IOException(UNSUPPORTED_FORMAT_MESSAGE);

    int[] dims;
    switch (mime) {
      case "image/png":
      case "image/jpeg":
      case "image/webp":
        dims = inspectWithBitmapFactoryAndExif(file);
        break;
      case "image/bmp":
        dims = inspectBmp(file);
        break;
      case "image/tiff":
        dims = inspectTiff(file);
        break;
      case "image/avif":
      case "image/heic":
      case "image/heif":
        dims = inspectIsobmff(file);
        break;
      case "image/jxl":
        dims = inspectJxl(file);
        break;
      default:
        throw new IOException(UNSUPPORTED_FORMAT_MESSAGE);
    }
    OriginalPolicy.dimensions(dims[0], dims[1]);
    return new Probe(mime, dims[0], dims[1]);
  }

  private static int[] inspectWithBitmapFactoryAndExif(File file) throws IOException {
    BitmapFactory.Options opts = new BitmapFactory.Options();
    opts.inJustDecodeBounds = true;
    BitmapFactory.decodeFile(file.getPath(), opts);
    OriginalPolicy.dimensions(opts.outWidth, opts.outHeight);
    int orientation = readExifOrientationSafe(file);
    boolean rotated = orientation >= 5 && orientation <= 8;
    return rotated ? new int[] {opts.outHeight, opts.outWidth} : new int[] {opts.outWidth, opts.outHeight};
  }

  private static int[] inspectBmp(File file) throws IOException {
    BitmapFactory.Options opts = new BitmapFactory.Options();
    opts.inJustDecodeBounds = true;
    BitmapFactory.decodeFile(file.getPath(), opts);
    if (opts.outWidth > 0 && opts.outHeight > 0) {
      return new int[] {opts.outWidth, opts.outHeight};
    }
    byte[] buf = new byte[32];
    try (RandomAccessFile raf = new RandomAccessFile(file, "r")) {
      if (raf.read(buf) < 26) throw new IOException("Invalid BMP header.");
    }
    int dibSize = readU32LE(buf, 14);
    int width;
    int height;
    if (dibSize == 12) {
      width = readU16LE(buf, 18);
      height = readU16LE(buf, 20);
    } else {
      width = readS32LE(buf, 18);
      height = Math.abs(readS32LE(buf, 22));
    }
    return new int[] {width, height};
  }

  private static int[] inspectTiff(File file) throws IOException {
    try (RandomAccessFile raf = new RandomAccessFile(file, "r")) {
      long fileLen = raf.length();
      if (fileLen < 8) throw new IOException("Invalid TIFF header.");
      byte[] hdr = new byte[8];
      raf.readFully(hdr);
      boolean le;
      if (hdr[0] == 0x49 && hdr[1] == 0x49 && hdr[2] == 0x2a && hdr[3] == 0x00) le = true;
      else if (hdr[0] == 0x4d && hdr[1] == 0x4d && hdr[2] == 0x00 && hdr[3] == 0x2a) le = false;
      else throw new IOException("Invalid TIFF header.");

      long ifdOffset = le ? readU32LEUnsigned(hdr, 4) : readU32BE(hdr, 4);
      if (ifdOffset < 8 || ifdOffset + 2 > fileLen) throw new IOException("Invalid TIFF IFD.");
      raf.seek(ifdOffset);
      byte[] countBytes = new byte[2];
      raf.readFully(countBytes);
      int count = le ? readU16LE(countBytes, 0) : readU16BE(countBytes, 0);

      int width = 0;
      int height = 0;
      int orientation = 1;
      byte[] entry = new byte[12];
      for (int i = 0; i < count && raf.getFilePointer() + 12 <= fileLen; i++) {
        raf.readFully(entry);
        int tag = le ? readU16LE(entry, 0) : readU16BE(entry, 0);
        int type = le ? readU16LE(entry, 2) : readU16BE(entry, 2);
        int value =
            type == 3
                ? (le ? readU16LE(entry, 8) : readU16BE(entry, 8))
                : (le ? readU32LE(entry, 8) : (int) readU32BE(entry, 8));
        if (tag == 256) width = value;
        else if (tag == 257) height = value;
        else if (tag == 274 && value >= 1 && value <= 8) orientation = value;
      }
      boolean rotated = orientation >= 5 && orientation <= 8;
      return rotated ? new int[] {height, width} : new int[] {width, height};
    }
  }

  private static int[] inspectIsobmff(File file) throws IOException {
    // Parse ISO-BMFF meta -> pitm / iprp -> ipco (ispe, irot, imir) + ipma so dimensions
    // and orientation are deterministic across API 24-36 and Robolectric JVM tests.
    int[] parsed = parseIsobmffMeta(file);
    if (parsed != null && parsed[0] > 0 && parsed[1] > 0) {
      return parsed;
    }
    return inspectWithBitmapFactoryAndExif(file);
  }

  private static int[] parseIsobmffMeta(File file) throws IOException {
    try (RandomAccessFile raf = new RandomAccessFile(file, "r")) {
      long fileLen = raf.length();
      long pos = 0;
      long metaStart = -1;
      long metaEnd = -1;
      while (pos + 8 <= fileLen) {
        raf.seek(pos);
        byte[] boxHdr = new byte[16];
        int n = raf.read(boxHdr, 0, 8);
        if (n < 8) break;
        long size = readU32BE(boxHdr, 0);
        String type = ascii(boxHdr, 4, 4);
        int headerLen = 8;
        if (size == 1) {
          if (pos + 16 > fileLen) break;
          raf.readFully(boxHdr, 8, 8);
          size = readU64BE(boxHdr, 8);
          headerLen = 16;
        } else if (size == 0) {
          size = fileLen - pos;
        }
        if (size < headerLen || pos + size > fileLen) break;
        if ("meta".equals(type)) {
          metaStart = pos + headerLen + 4; // FullBox version + flags
          metaEnd = pos + size;
          break;
        }
        pos += size;
      }
      if (metaStart < 0 || metaStart >= metaEnd) return null;
      // Read the meta box (capped at 2 MiB for safety; metadata is typically a few KiB).
      long metaLen = metaEnd - metaStart;
      if (metaLen > 2L * 1024 * 1024) return null;
      byte[] meta = new byte[(int) metaLen];
      raf.seek(metaStart);
      raf.readFully(meta);

      int primaryItemId = -1;
      List<int[]> ispeList = new ArrayList<>();
      Map<Integer, int[]> propIspe = new HashMap<>();
      Map<Integer, int[]> propClap = new HashMap<>();
      Map<Integer, Integer> propIrot = new HashMap<>();
      Map<Integer, Boolean> propImir = new HashMap<>();
      Map<Integer, List<Integer>> itemProps = new HashMap<>();

      int p = 0;
      while (p + 8 <= meta.length) {
        long size = readU32BE(meta, p);
        String type = ascii(meta, p + 4, 4);
        int headerLen = 8;
        if (size == 1 && p + 16 <= meta.length) {
          size = readU64BE(meta, p + 8);
          headerLen = 16;
        } else if (size == 0) {
          size = meta.length - p;
        }
        if (size < headerLen || p + size > meta.length) break;
        int bodyStart = p + headerLen;
        int boxEnd = (int) (p + size);

        if ("pitm".equals(type) && bodyStart + 6 <= boxEnd) {
          int version = meta[bodyStart] & 0xff;
          primaryItemId =
              version == 0
                  ? readU16BE(meta, bodyStart + 4)
                  : (bodyStart + 8 <= boxEnd ? (int) readU32BE(meta, bodyStart + 4) : -1);
        } else if ("iprp".equals(type)) {
          parseIprp(
              meta, bodyStart, boxEnd, ispeList, propIspe, propClap, propIrot, propImir, itemProps);
        }
        p = boxEnd;
      }

      int width = 0;
      int height = 0;
      int clapWidth = 0;
      int clapHeight = 0;
      boolean hasContainerTransform = false;
      int irotAngle = 0;

      if (primaryItemId >= 0 && itemProps.containsKey(primaryItemId)) {
        for (int propIdx : itemProps.get(primaryItemId)) {
          if (propIspe.containsKey(propIdx)) {
            int[] wh = propIspe.get(propIdx);
            width = wh[0];
            height = wh[1];
          }
          if (propClap.containsKey(propIdx)) {
            int[] wh = propClap.get(propIdx);
            clapWidth = wh[0];
            clapHeight = wh[1];
          }
          if (propIrot.containsKey(propIdx)) {
            irotAngle = propIrot.get(propIdx);
            hasContainerTransform = true;
          }
          if (Boolean.TRUE.equals(propImir.get(propIdx))) {
            hasContainerTransform = true;
          }
        }
      }
      if (width <= 0 || height <= 0) {
        // Fallback: pick largest ispe (handles grid containers without pitm match).
        long bestArea = 0;
        for (int[] wh : ispeList) {
          long area = (long) wh[0] * wh[1];
          if (area > bestArea) {
            bestArea = area;
            width = wh[0];
            height = wh[1];
          }
        }
        if (clapWidth <= 0 && !propClap.isEmpty()) {
          int[] wh = propClap.values().iterator().next();
          clapWidth = wh[0];
          clapHeight = wh[1];
        }
        if (!propIrot.isEmpty()) {
          irotAngle = propIrot.values().iterator().next();
          hasContainerTransform = true;
        }
        if (!propImir.isEmpty()) {
          hasContainerTransform = true;
        }
      }
      if (clapWidth > 0 && clapHeight > 0 && clapWidth <= width && clapHeight <= height) {
        width = clapWidth;
        height = clapHeight;
      }
      if (width <= 0 || height <= 0) return null;

      boolean rotated;
      if (hasContainerTransform) {
        // irot angle: 0=0°, 1=90° CCW, 2=180°, 3=270° CCW.
        rotated = (irotAngle & 3) == 1 || (irotAngle & 3) == 3;
      } else {
        int orientation = readExifOrientationSafe(file);
        rotated = orientation >= 5 && orientation <= 8;
      }
      return rotated ? new int[] {height, width} : new int[] {width, height};
    }
  }

  private static void parseIprp(
      byte[] buf,
      int start,
      int end,
      List<int[]> ispeList,
      Map<Integer, int[]> propIspe,
      Map<Integer, int[]> propClap,
      Map<Integer, Integer> propIrot,
      Map<Integer, Boolean> propImir,
      Map<Integer, List<Integer>> itemProps) {
    int p = start;
    while (p + 8 <= end) {
      long size = readU32BE(buf, p);
      String type = ascii(buf, p + 4, 4);
      int headerLen = 8;
      if (size == 1 && p + 16 <= end) {
        size = readU64BE(buf, p + 8);
        headerLen = 16;
      } else if (size == 0) {
        size = end - p;
      }
      if (size < headerLen || p + size > end) break;
      int bodyStart = p + headerLen;
      int boxEnd = (int) (p + size);

      if ("ipco".equals(type)) {
        int propIndex = 1; // 1-based property indices in ipma
        int cp = bodyStart;
        while (cp + 8 <= boxEnd) {
          long csize = readU32BE(buf, cp);
          String ctype = ascii(buf, cp + 4, 4);
          int cHeader = 8;
          if (csize == 1 && cp + 16 <= boxEnd) {
            csize = readU64BE(buf, cp + 8);
            cHeader = 16;
          } else if (csize == 0) {
            csize = boxEnd - cp;
          }
          if (csize < cHeader || cp + csize > boxEnd) break;
          int cBody = cp + cHeader;
          int cEnd = (int) (cp + csize);
          if ("ispe".equals(ctype) && cBody + 12 <= cEnd) {
            int w = (int) readU32BE(buf, cBody + 4);
            int h = (int) readU32BE(buf, cBody + 8);
            int[] wh = new int[] {w, h};
            ispeList.add(wh);
            propIspe.put(propIndex, wh);
          } else if ("clap".equals(ctype) && cBody + 16 <= cEnd) {
            long wn = readU32BE(buf, cBody);
            long wd = readU32BE(buf, cBody + 4);
            long hn = readU32BE(buf, cBody + 8);
            long hd = readU32BE(buf, cBody + 12);
            if (wd > 0 && hd > 0) {
              int cw = (int) (wn / wd);
              int ch = (int) (hn / hd);
              if (cw > 0 && ch > 0) propClap.put(propIndex, new int[] {cw, ch});
            }
          } else if ("irot".equals(ctype) && cBody + 1 <= cEnd) {
            propIrot.put(propIndex, buf[cBody] & 0x03);
          } else if ("imir".equals(ctype) && cBody + 1 <= cEnd) {
            propImir.put(propIndex, true);
          }
          propIndex++;
          cp = cEnd;
        }
      } else if ("ipma".equals(type) && bodyStart + 8 <= boxEnd) {
        int version = buf[bodyStart] & 0xff;
        int flags =
            ((buf[bodyStart + 1] & 0xff) << 16)
                | ((buf[bodyStart + 2] & 0xff) << 8)
                | (buf[bodyStart + 3] & 0xff);
        long entryCount = readU32BE(buf, bodyStart + 4);
        int mp = bodyStart + 8;
        boolean largeProp = (flags & 1) != 0;
        for (long i = 0; i < entryCount && mp < boxEnd; i++) {
          int itemId;
          if (version < 1) {
            if (mp + 2 > boxEnd) break;
            itemId = readU16BE(buf, mp);
            mp += 2;
          } else {
            if (mp + 4 > boxEnd) break;
            itemId = (int) readU32BE(buf, mp);
            mp += 4;
          }
          if (mp + 1 > boxEnd) break;
          int assocCount = buf[mp++] & 0xff;
          List<Integer> list = itemProps.computeIfAbsent(itemId, k -> new ArrayList<>());
          for (int j = 0; j < assocCount; j++) {
            if (largeProp) {
              if (mp + 2 > boxEnd) break;
              int idx = readU16BE(buf, mp) & 0x7fff;
              mp += 2;
              list.add(idx);
            } else {
              if (mp + 1 > boxEnd) break;
              int idx = buf[mp++] & 0x7f;
              list.add(idx);
            }
          }
        }
      }
      p = boxEnd;
    }
  }

  private static int[] inspectJxl(File file) throws IOException {
    byte[] codestream = extractJxlCodestreamHeader(file);
    if (codestream == null || codestream.length < 3) {
      throw new IOException("Invalid JPEG XL header.");
    }
    if ((codestream[0] & 0xff) != 0xff || (codestream[1] & 0xff) != 0x0a) {
      throw new IOException("Invalid JPEG XL codestream signature.");
    }
    BitReader bits = new BitReader(codestream, 2);
    boolean small = bits.readBits(1) == 1;
    int height;
    if (small) {
      height = (bits.readBits(5) + 1) * 8;
    } else {
      height = 1 + readJxlU32(bits, 9, 13, 18, 30);
    }
    int ratio = bits.readBits(3);
    int width;
    if (ratio == 0) {
      if (small) {
        width = (bits.readBits(5) + 1) * 8;
      } else {
        width = 1 + readJxlU32(bits, 9, 13, 18, 30);
      }
    } else {
      width =
          switch (ratio) {
            case 1 -> height;
            case 2 -> (height * 12) / 10;
            case 3 -> (height * 4) / 3;
            case 4 -> (height * 3) / 2;
            case 5 -> (height * 16) / 9;
            case 6 -> (height * 5) / 4;
            case 7 -> height * 2;
            default -> height;
          };
    }
    return new int[] {width, height};
  }

  private static int readJxlU32(BitReader bits, int b0, int b1, int b2, int b3) {
    int selector = bits.readBits(2);
    return switch (selector) {
      case 0 -> bits.readBits(b0);
      case 1 -> bits.readBits(b1);
      case 2 -> bits.readBits(b2);
      default -> bits.readBits(b3);
    };
  }

  private static byte[] extractJxlCodestreamHeader(File file) throws IOException {
    try (RandomAccessFile raf = new RandomAccessFile(file, "r")) {
      long fileLen = raf.length();
      byte[] sig = new byte[12];
      int n = raf.read(sig);
      if (n < 2) return null;
      if ((sig[0] & 0xff) == 0xff && (sig[1] & 0xff) == 0x0a) {
        int toRead = (int) Math.min(64, fileLen);
        byte[] out = new byte[toRead];
        raf.seek(0);
        raf.readFully(out);
        return out;
      }
      // ISO-BMFF JXL container: find jxlc or first jxlp box.
      long pos = 0;
      while (pos + 8 <= fileLen) {
        raf.seek(pos);
        byte[] hdr = new byte[16];
        if (raf.read(hdr, 0, 8) < 8) break;
        long size = readU32BE(hdr, 0);
        String type = ascii(hdr, 4, 4);
        int headerLen = 8;
        if (size == 1) {
          if (pos + 16 > fileLen) break;
          raf.readFully(hdr, 8, 8);
          size = readU64BE(hdr, 8);
          headerLen = 16;
        } else if (size == 0) {
          size = fileLen - pos;
        }
        if (size < headerLen || pos + size > fileLen) break;
        if ("jxlc".equals(type) || "jxlp".equals(type)) {
          long dataStart = pos + headerLen + ("jxlp".equals(type) ? 4 : 0);
          long avail = pos + size - dataStart;
          if (avail <= 0) return null;
          int toRead = (int) Math.min(64, avail);
          byte[] out = new byte[toRead];
          raf.seek(dataStart);
          raf.readFully(out);
          return out;
        }
        pos += size;
      }
      return null;
    }
  }

  private static final class BitReader {
    private final byte[] data;
    private int bitOffset;

    BitReader(byte[] data, int byteOffset) {
      this.data = data;
      this.bitOffset = byteOffset * 8;
    }

    int readBits(int count) {
      int value = 0;
      for (int i = 0; i < count; i++) {
        int byteIdx = bitOffset >>> 3;
        if (byteIdx >= data.length) return value;
        int bit = (data[byteIdx] >>> (bitOffset & 7)) & 1;
        value |= bit << i;
        bitOffset++;
      }
      return value;
    }
  }

  private static int readExifOrientationSafe(File file) {
    try {
      return new ExifInterface(file.getPath())
          .getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL);
    } catch (IOException | RuntimeException ignored) {
      return ExifInterface.ORIENTATION_NORMAL;
    }
  }

  private static String ascii(byte[] data, int offset, int length) {
    return new String(data, offset, length, StandardCharsets.US_ASCII);
  }

  private static int readU16LE(byte[] data, int off) {
    return (data[off] & 0xff) | ((data[off + 1] & 0xff) << 8);
  }

  private static int readU16BE(byte[] data, int off) {
    return ((data[off] & 0xff) << 8) | (data[off + 1] & 0xff);
  }

  private static int readS32LE(byte[] data, int off) {
    return (data[off] & 0xff)
        | ((data[off + 1] & 0xff) << 8)
        | ((data[off + 2] & 0xff) << 16)
        | ((data[off + 3] & 0xff) << 24);
  }

  private static int readU32LE(byte[] data, int off) {
    return readS32LE(data, off);
  }

  private static long readU32LEUnsigned(byte[] data, int off) {
    return readS32LE(data, off) & 0xffffffffL;
  }

  private static long readU32BE(byte[] data, int off) {
    return ((long) (data[off] & 0xff) << 24)
        | ((long) (data[off + 1] & 0xff) << 16)
        | ((long) (data[off + 2] & 0xff) << 8)
        | (data[off + 3] & 0xff);
  }

  private static long readU64BE(byte[] data, int off) {
    long hi = readU32BE(data, off);
    long lo = readU32BE(data, off + 4);
    return (hi << 32) | lo;
  }
}
