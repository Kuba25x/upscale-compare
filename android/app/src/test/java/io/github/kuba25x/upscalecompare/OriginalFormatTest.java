package io.github.kuba25x.upscalecompare;

import static org.junit.Assert.*;

import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.GraphicsMode;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 33)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
public class OriginalFormatTest {
  @Rule public TemporaryFolder folder = new TemporaryFolder();

  private File fixture(String name) {
    File file = new File("../../tests/fixtures", name);
    assertTrue("Missing fixture " + file.getAbsolutePath(), file.isFile());
    return file;
  }

  private File copyFixture(String name) throws IOException {
    File source = fixture(name);
    File dest = folder.newFile(name);
    Files.write(dest.toPath(), Files.readAllBytes(source.toPath()));
    return dest;
  }

  @Test
  public void detectsAllExtendedFormatsAndDimensionsFromRealFixtures() throws Exception {
    Object[][] cases = {
      {"pattern.jpg", "image/jpeg", 64, 48},
      {"pattern.webp", "image/webp", 64, 48},
      {"pattern.avif", "image/avif", 64, 48},
      {"pattern.bmp", "image/bmp", 64, 48},
      {"pattern.tiff", "image/tiff", 64, 48},
      {"rotated.tiff", "image/tiff", 48, 64},
      {"pattern.heic", "image/heic", 64, 48},
      {"rotated.heic", "image/heic", 48, 64},
      {"pattern.heif", "image/heif", 64, 48},
      {"pattern.jxl", "image/jxl", 64, 48},
    };
    for (Object[] testCase : cases) {
      String fileName = (String) testCase[0];
      String expectedMime = (String) testCase[1];
      int expectedW = (int) testCase[2];
      int expectedH = (int) testCase[3];

      File file = copyFixture(fileName);
      byte[] bytes = Files.readAllBytes(file.toPath());
      assertEquals(
          "detectMime for " + fileName,
          expectedMime,
          OriginalFormat.detectMime(new ByteArrayInputStream(bytes)));

      OriginalFormat.Probe info = OriginalFormat.inspectFile(file);
      assertEquals("inspectFile mime for " + fileName, expectedMime, info.mimeType());
      assertEquals("inspectFile width for " + fileName, expectedW, info.width());
      assertEquals("inspectFile height for " + fileName, expectedH, info.height());
    }
  }

  @Test
  public void detectsContainerWrappedJxlAndInspectsDimensions() throws Exception {
    byte[] codestream = Files.readAllBytes(fixture("pattern.jxl").toPath());
    // Wrap codestream inside ISO-BMFF JXL signature box + jxlc box.
    byte[] sigBox = new byte[] {0, 0, 0, 12, 'J', 'X', 'L', ' ', 0x0d, 0x0a, (byte) 0x87, 0x0a};
    int jxlcSize = 8 + codestream.length;
    byte[] container = new byte[sigBox.length + jxlcSize];
    System.arraycopy(sigBox, 0, container, 0, sigBox.length);
    container[sigBox.length] = (byte) ((jxlcSize >>> 24) & 0xff);
    container[sigBox.length + 1] = (byte) ((jxlcSize >>> 16) & 0xff);
    container[sigBox.length + 2] = (byte) ((jxlcSize >>> 8) & 0xff);
    container[sigBox.length + 3] = (byte) (jxlcSize & 0xff);
    container[sigBox.length + 4] = 'j';
    container[sigBox.length + 5] = 'x';
    container[sigBox.length + 6] = 'l';
    container[sigBox.length + 7] = 'c';
    System.arraycopy(codestream, 0, container, sigBox.length + 8, codestream.length);

    File file = folder.newFile("wrapped.jxl");
    Files.write(file.toPath(), container);

    assertEquals("image/jxl", OriginalFormat.detectMime(new ByteArrayInputStream(container)));
    OriginalFormat.Probe info = OriginalFormat.inspectFile(file);
    assertEquals("image/jxl", info.mimeType());
    assertEquals(64, info.width());
    assertEquals(48, info.height());
  }

  @Test
  public void rejectsUnsupportedFormats() throws Exception {
    assertNull(
        OriginalFormat.detectMime(
            new ByteArrayInputStream("GIF89a000000".getBytes(StandardCharsets.US_ASCII))));
    assertNull(
        OriginalFormat.detectMime(
            new ByteArrayInputStream("<svg></svg>".getBytes(StandardCharsets.US_ASCII))));
    File bad = folder.newFile("bad.gif");
    Files.write(bad.toPath(), "GIF89a000000".getBytes(StandardCharsets.US_ASCII));
    assertThrows(IOException.class, () -> OriginalFormat.inspectFile(bad));
  }
}
