import {
  useCallback,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
} from 'react';
import {
  ArrowLeftRight,
  Check,
  ChevronDown,
  Columns2,
  Columns3,
  Download,
  ExternalLink,
  Github,
  ImagePlus,
  LoaderCircle,
  Minus,
  Pencil,
  Plus,
  Share2,
  SplitSquareHorizontal,
  Upload,
  X,
} from 'lucide-react';
import {
  MAX_DIMENSION,
  MAX_FILE_BYTES,
  MAX_IMAGES,
  MAX_PIXELS,
  MAX_SIDE_PANES,
  MIN_SIDE_PANES,
  SUPPORTED_IMAGE_FORMAT_NAMES,
  emptyMetadata,
  slotLabel,
  type AlignmentChoices,
  type AlignmentMode,
  type LocalConfig,
  type LocalImage,
  type Metadata,
} from '../shared/model';
import { API_URL, fetchComparison, publicImageUrl } from './lib/api';
import { ANDROID_MODE, DEMO_MODE, SHARING_UNAVAILABLE_MESSAGE } from './lib/config';
import { FILE_INPUT_ACCEPT, SUPPORTED_FORMATS_LIST } from './lib/image-formats';
import { formatBytes, loadImage } from './lib/images';
import { getEmbeddedSessionMetadata, maybePopulateSessionMetadata } from './lib/embedded-metadata';
import { webCommitLabel } from './lib/release-label';
import { Viewer, type FullscreenControl } from './components/Viewer';
import { ChoiceMenu } from './components/ChoiceMenu';
import { CustomScrollArea } from './components/CustomScrollArea';
import { DesktopImageName } from './components/DesktopImageName';
import { useAnchoredPopover } from './components/useAnchoredPopover';
import { GestureDiagnostics } from './components/GestureDiagnostics';
import { InstallationHelp } from './components/InstallationHelp';
import { Modal, ModalCustomScrollbarContext } from './components/Modal';
import { ScrollableUploadList } from './components/ScrollableUploadList';
import { MetadataEditor } from './components/MetadataEditor';
import { readDeletionKey, ShareDialog, type Published } from './components/ShareDialog';
import { PublicationRecoveryDialog } from './components/PublicationRecoveryDialog';
import { JOURNAL_CHANGED, pendingPublications } from './lib/publication-journal';
import {
  activePaneCountFor,
  activeSlotsFor,
  changeAlignmentMulti,
  choiceFor,
  firstMismatchedActiveSlot,
  imagePair,
  removeImagesConfig,
  replaceOneImageConfig,
  retainChoices,
  selectImages,
  selectMultiPaneSlot,
  setSidePanesConfig,
} from './lib/alignment';
import { AlignmentOptions, AlignmentDialog } from './components/ImageAlignment';
import {
  createWebSessionStore,
  requestPersistentStorage,
  webSessionError,
  type LocalSession,
} from './lib/web-session';

import type { AndroidImage, AndroidImageSource } from './lib/android';
import type { AndroidServices } from './lib/android-services';
import {
  WEB_PRESENTATION,
  presentationClasses,
  type ComparisonPresentation,
} from './lib/comparison-presentation';

const SOURCE = 'https://github.com/Kuba25x/upscale-compare';
const WINDOWS_RELEASES_URL = `${SOURCE}/releases?q=Windows`;
// Keep browser coverage of the existing publication flow on disposable loopback fixtures.
const loopbackHosts = ['localhost', '127.0.0.1'];
const localSharingTest =
  !DEMO_MODE &&
  import.meta.env.VITE_LOCAL_SHARING_TEST_UI === 'true' &&
  loopbackHosts.includes(location.hostname) &&
  loopbackHosts.includes(new URL(API_URL, location.href).hostname);
const initialConfig: LocalConfig = {
  mode: 'split',
  selected: [0, 1],
  divider: 0.5,
  view: { zoom: null, center: { x: 0, y: 0 } },
};
type UploadAction = { kind: 'all' | 'add' } | { kind: 'one'; index: number };
const defaultLabel = (image: LocalImage) =>
  image.name.replace(/\.[^.]+$/, '').slice(0, 120) || 'Screenshot';

const noChoices: AlignmentChoices = [];
const ANDROID_IMAGE_SOURCES: { value: AndroidImageSource; label: string }[] = [
  { value: 'photos', label: 'Photos — system Photo Picker' },
  { value: 'files', label: 'Files — document picker' },
];

function AndroidThumbnail({
  id,
  load,
  fallbackUrl,
}: {
  id: string;
  load: AndroidServices['loadAndroidThumbnail'];
  fallbackUrl?: string;
}) {
  const [src, setSrc] = useState<string>();
  useEffect(() => {
    let active = true;
    void load(id)
      .then((dataUrl) => {
        if (active) setSrc(dataUrl ?? fallbackUrl);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [id, load, fallbackUrl]);
  return <img src={src} alt="" />;
}

interface AppProps {
  android?: AndroidServices;
  presentation?: ComparisonPresentation;
  onSetMinimalist?: (minimalist: boolean) => Promise<void>;
  renderFullscreenControl?: FullscreenControl;
  className?: string;
  installedAndroidFullscreen?: boolean;
  minimalistExitLabel?: string;
  displayError?: { message: string };
  desktopImageControls?: boolean;
  desktopMultiPane?: boolean;
  installedPwa?: boolean;
  observePortraitImagePanel?: (panel: HTMLDivElement) => (() => void) | undefined;
}
export default function App({
  android,
  presentation = WEB_PRESENTATION,
  onSetMinimalist,
  renderFullscreenControl,
  className = '',
  installedAndroidFullscreen = false,
  minimalistExitLabel,
  displayError,
  desktopImageControls = false,
  desktopMultiPane = false,
  installedPwa = false,
  observePortraitImagePanel,
}: AppProps = {}) {
  const [images, setImages] = useState<LocalImage[]>([]);
  const [metadata, setMetadata] = useState<Metadata>(emptyMetadata);
  const [config, setConfig] = useState<LocalConfig>(initialConfig);
  const [alignmentChoices, setAlignmentChoices] = useState<AlignmentChoices>(noChoices);
  const [webSession] = useState(() => (ANDROID_MODE ? undefined : createWebSessionStore()));
  const [storageError, setStorageError] = useState('');
  const requestedPersistence = useRef(false);
  const lastSaved = useRef<LocalSession | null>(null);
  const [modal, setModal] = useState<
    | 'upload'
    | 'upload-help'
    | 'upload-privacy'
    | 'upload-formats'
    | 'metadata'
    | 'share'
    | 'help'
    | 'privacy'
    | 'formats'
    | 'windows'
    | 'recovery'
    | 'alignment'
    | null
  >(null);
  const phone = presentation.phone;
  const phonePortrait = phone === 'portrait';
  const phoneLandscape = phone === 'landscape';
  const [phonePopovers, setPhonePopovers] = useState<string[]>([]);
  const trackPhonePopover = useCallback((id: string, open: boolean) => {
    setPhonePopovers((previous) => {
      if (previous.includes(id) === open) return previous;
      return open ? [...previous, id] : previous.filter((entry) => entry !== id);
    });
  }, []);
  const onPhonePopoverChange = android ? trackPhonePopover : undefined;
  const manageHelpOpen = modal === 'upload-help' || modal === 'upload-privacy';
  const manageFormatsOpen = modal === 'upload-formats';
  const managing = modal === 'upload' || manageHelpOpen || manageFormatsOpen;
  const closePrivacy = () => setModal(manageHelpOpen ? 'upload-help' : null);
  const [error, setError] = useState('');
  const [androidImageSource, setAndroidImageSource] = useState<AndroidImageSource>('photos');
  const [loading, setLoading] = useState(true);
  const currentImages = useRef(images);
  currentImages.current = images;
  const savingImages = useRef(false);
  const headerControls = useRef<HTMLDivElement>(null);
  const manageTrigger = useRef<HTMLButtonElement>(null);
  const uploadList = useRef<HTMLDivElement>(null);
  const addImagesButton = useRef<HTMLButtonElement>(null);
  const phoneHelpButton = useRef<HTMLButtonElement>(null);
  const manageFormatsButton = useRef<HTMLButtonElement>(null);
  const focusAfterClose = useRef(false);
  const focusAfterRemoval = useRef<number | null>(null);
  const focusAfterHelp = useRef(false);
  const focusAfterFormats = useRef(false);
  const closeHelp = () => {
    focusAfterHelp.current = Boolean(phoneHelpButton.current);
    setModal(manageHelpOpen ? 'upload' : null);
  };
  const closeFormats = () => {
    focusAfterFormats.current = manageFormatsOpen;
    setModal(manageFormatsOpen ? 'upload' : null);
  };
  const previousLayout = useRef({ phone, managing });
  useLayoutEffect(() => {
    const previous = previousLayout.current;
    previousLayout.current = { phone, managing };
    // Rotation or Escape can remove the focused editor before it receives blur.
    if (previous.phone && (phone !== previous.phone || (previous.managing && !managing)))
      setImages((images) =>
        images.every((image) => image.label.trim())
          ? images
          : images.map((image) =>
              image.label.trim() ? image : { ...image, label: defaultLabel(image) },
            ),
      );
  }, [phone, managing]);
  useEffect(() => {
    if (focusAfterHelp.current && (modal === null || modal === 'upload')) {
      focusAfterHelp.current = false;
      phoneHelpButton.current?.focus({ preventScroll: true });
    }
    if (focusAfterFormats.current && modal === 'upload') {
      focusAfterFormats.current = false;
      manageFormatsButton.current?.focus({ preventScroll: true });
    }
    if (modal === null && focusAfterClose.current) {
      focusAfterClose.current = false;
      manageTrigger.current?.focus({ preventScroll: true });
    }
    if (modal === 'upload' && !loading && focusAfterRemoval.current !== null) {
      const buttons = uploadList.current?.querySelectorAll<HTMLButtonElement>('.icon-button');
      const next = buttons?.[Math.min(focusAfterRemoval.current, buttons.length - 1)];
      focusAfterRemoval.current = null;
      (next ?? addImagesButton.current)?.focus();
    }
  }, [modal, images, loading]);
  const minimalist = presentation.minimalist;
  const compactLayout = presentation.compact;
  const desktopMultiPaneAllowed = Boolean(
    !ANDROID_MODE && desktopMultiPane && !phone && !compactLayout,
  );
  const mobileLandscapeMultiPane = Boolean(phoneLandscape || (compactLayout && !phonePortrait));
  const multiPaneAllowed = desktopMultiPaneAllowed || mobileLandscapeMultiPane;
  const showWindowsDownload = Boolean(
    !ANDROID_MODE && desktopImageControls && !phone && !compactLayout,
  );
  const [imagePanelOpen, setImagePanelOpen] = useState(false);
  const imagePanel = useRef<HTMLDivElement>(null);
  const imagePanelToggle = useRef<HTMLButtonElement>(null);
  const compactWeb = !ANDROID_MODE && compactLayout;
  useLayoutEffect(() => {
    if (!ANDROID_MODE) setImagePanelOpen(false);
  }, [compactLayout]);
  useLayoutEffect(() => {
    if (compactWeb && !imagePanelOpen && imagePanel.current?.contains(document.activeElement))
      imagePanelToggle.current?.focus({ preventScroll: true });
  }, [compactWeb, imagePanelOpen]);
  useEffect(() => {
    if (displayError) setError(displayError.message);
  }, [displayError]);
  const [restored, setRestored] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [route, setRoute] = useState(location.hash);
  const [published, setPublished] = useState<Published>();
  const [publishedSnapshot, setPublishedSnapshot] = useState('');
  const [readOnly, setReadOnly] = useState(false);
  const [pendingCount, setPendingCount] = useState(() =>
    localSharingTest ? pendingPublications().length : 0,
  );
  useEffect(() => {
    if (!localSharingTest) return;
    const update = () => setPendingCount(pendingPublications().length);
    window.addEventListener(JOURNAL_CHANGED, update);
    window.addEventListener('storage', update);
    return () => {
      window.removeEventListener(JOURNAL_CHANGED, update);
      window.removeEventListener('storage', update);
    };
  }, []);
  useEffect(() => {
    if (!android) return;
    const listener = android.app.addListener('appRestoredResult', (result) => {
      if (result.pluginId !== 'Originals' || result.methodName !== 'pick') return;
      if (result.success && Array.isArray(result.data?.images)) {
        void android
          .discardOriginals(result.data.images)
          .catch((reason) => setError(reason.message));
      }
      setError(
        'Import was interrupted when Android restarted the app. Please choose the files again.',
      );
    });
    return () => {
      void listener.then((handle) => handle.remove());
    };
  }, [android]);
  useEffect(() => {
    let active = true;
    const restore = android ? android.restoreAndroidSession() : webSession!.restore();
    void restore
      .then((session) => {
        if (!active || (!android && !DEMO_MODE && location.hash.startsWith('#c/'))) {
          session?.images.forEach((image) => {
            if ('file' in image) URL.revokeObjectURL(image.url);
          });
          return;
        }
        if (!session) return;
        const pair = imagePair(session.images, session.config.selected);
        const choices =
          session.alignmentChoices ?? (pair ? [{ pair, mode: 'original' as const }] : noChoices);
        lastSaved.current = { ...session, alignmentChoices: choices };
        setImages(session.images);
        setMetadata(session.metadata);
        setConfig(session.config);
        setAlignmentChoices(choices);
      })
      .catch((reason) => {
        if (active) setError(`Could not restore the local session: ${reason.message}`);
      })
      .finally(() => {
        if (active) {
          setRestored(true);
          setLoading(false);
        }
      });
    return () => {
      active = false;
    };
  }, [android, webSession]);
  const snapshot: LocalSession = { images, metadata, config, alignmentChoices };
  const latestSession = useRef(snapshot);
  latestSession.current = snapshot;
  useEffect(() => {
    if (!restored || loading || route || readOnly || images.length === 0) return;
    const save = () => {
      const current = latestSession.current;
      if (
        savingImages.current ||
        current.images !== images ||
        current.config !== config ||
        current.metadata !== metadata ||
        current.alignmentChoices !== alignmentChoices
      )
        return;
      const saved = lastSaved.current;
      if (
        saved?.images === images &&
        saved.config === config &&
        saved.metadata === metadata &&
        saved.alignmentChoices === alignmentChoices
      )
        return;
      lastSaved.current = current;
      const persisted = android ? android.saveAndroidSession(current) : webSession!.save(current);
      return persisted
        .then((result) => {
          if (result?.warning) setError(result.warning);
          if (!android) setStorageError('');
        })
        .catch((reason) => {
          if (lastSaved.current === current) lastSaved.current = saved;
          if (android) setError(`Could not save the local session: ${reason.message}`);
          else setStorageError(webSessionError(reason));
        });
    };
    const previous = lastSaved.current;
    const immediate =
      previous?.alignmentChoices !== alignmentChoices ||
      previous?.images !== images ||
      previous?.metadata !== metadata ||
      previous?.config.selected !== config.selected ||
      previous?.config.mode !== config.mode ||
      previous?.config.sidePanes !== config.sidePanes ||
      previous?.config.extraSelected !== config.extraSelected;
    if (immediate) void save();
    const timer = immediate ? undefined : window.setTimeout(() => void save(), 250);
    const listener = android?.app.addListener('appStateChange', ({ isActive }) => {
      if (!isActive) void save();
    });
    const onVisibility = () => {
      if (document.hidden) void save();
    };
    if (!android) document.addEventListener('visibilitychange', onVisibility);
    return () => {
      clearTimeout(timer);
      void listener?.then((handle) => handle.remove());
      if (!android) document.removeEventListener('visibilitychange', onVisibility);
    };
  }, [
    android,
    webSession,
    images,
    metadata,
    config,
    alignmentChoices,
    restored,
    loading,
    route,
    readOnly,
  ]);
  useEffect(() => {
    if (restored && !loading && minimalist && images.length === 0) void onSetMinimalist?.(false);
  }, [images.length, restored, loading, minimalist, onSetMinimalist]);
  const fileInput = useRef<HTMLInputElement>(null);
  const uploadAction = useRef<UploadAction>({ kind: 'all' });
  const dragDepth = useRef(0);
  const updateConfig = useCallback(
    (update: (previous: LocalConfig) => LocalConfig) => setConfig(update),
    [],
  );
  const help = useCallback(() => setModal('help'), []);
  const details = useCallback(() => setModal('metadata'), []);
  useEffect(() => {
    const hashChange = () => setRoute(location.hash);
    window.addEventListener('hashchange', hashChange);
    return () => {
      window.removeEventListener('hashchange', hashChange);
      for (const image of currentImages.current)
        if (image.file || image.url.startsWith('blob:')) URL.revokeObjectURL(image.url);
    };
  }, []);
  useEffect(() => {
    let active = true;
    if (!route || !restored) return;
    setModal(null);
    if (DEMO_MODE) {
      setError(SHARING_UNAVAILABLE_MESSAGE);
      return;
    }
    const match = route.match(/^#c\/([a-f0-9]{16})$/);
    if (!match) {
      setError('This comparison link is invalid.');
      return;
    }
    setLoading(true);
    setError('');
    fetchComparison(match[1])
      .then(async (comparison) => {
        const loaded = await Promise.all(
          comparison.images.map(async (image, index) => {
            const url = publicImageUrl(comparison.id, index),
              bitmap = new Image();
            bitmap.src = url;
            await bitmap.decode();
            return { ...image, url, id: `shared-${index}` };
          }),
        );
        if (!active) return;
        currentImages.current.forEach((image) => {
          if (image.file || image.url.startsWith('blob:')) URL.revokeObjectURL(image.url);
        });
        setImages(loaded);
        setMetadata(comparison.metadata);
        const { alignment, ...viewConfig } = comparison.config;
        const pair = imagePair(loaded, viewConfig.selected);
        setConfig(viewConfig);
        setAlignmentChoices(pair && alignment ? [{ pair, mode: alignment }] : noChoices);
        setReadOnly(true);
        setPublished({
          id: comparison.id,
          shareUrl: `${API_URL}/s/${comparison.id}`,
          deleteToken: readDeletionKey(comparison.id),
        });
        document.title = `${comparison.metadata.game || 'Shared comparison'} — Upscale Compare`;
      })
      .catch((reason) => {
        if (active) setError(reason.message || 'The comparison images could not be loaded.');
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [route, restored]);
  const commitImages = async (
    nextImages: LocalImage[],
    nextConfig: LocalConfig,
    nextMetadata = metadata,
    nextChoices = retainChoices(alignmentChoices, nextImages),
    clear = false,
  ) => {
    const nextSession = {
      images: nextImages,
      config: nextConfig,
      metadata: nextMetadata,
      alignmentChoices: nextChoices,
    };
    savingImages.current = true;
    try {
      if (android) {
        const result = await android.saveAndroidSession(nextSession);
        if (result.warning) setError(result.warning);
        setRestored(true);
      } else {
        try {
          await webSession!.save(nextSession, clear);
          setStorageError('');
        } catch (reason) {
          if (clear) throw new Error(webSessionError(reason));
          setStorageError(webSessionError(reason));
        }
      }
      lastSaved.current = nextSession;
    } finally {
      savingImages.current = false;
    }
    const keptUrls = new Set(nextImages.map((image) => image.url));
    const staleUrls = images
      .filter((image) => (image.file || image.url.startsWith('blob:')) && !keptUrls.has(image.url))
      .map((image) => image.url);
    currentImages.current = nextImages;
    setImages(nextImages);
    setConfig(nextConfig);
    setMetadata(nextMetadata);
    setAlignmentChoices(nextChoices);
    setPublished(undefined);
    if (staleUrls.length) {
      setTimeout(() => {
        for (const url of staleUrls) URL.revokeObjectURL(url);
      }, 0);
    }
  };
  const removeImages = async (index?: number, restoreFocus = true) => {
    if (loading) return false;
    const nextImages = index === undefined ? [] : images.filter((_, i) => i !== index);
    const nextChoices = retainChoices(alignmentChoices, nextImages);
    const nextConfig = removeImagesConfig(config, images, nextImages, nextChoices, initialConfig);
    setLoading(true);
    setError('');
    if (restoreFocus) focusAfterRemoval.current = index ?? 0;
    try {
      await commitImages(
        nextImages,
        nextConfig,
        nextImages.length ? metadata : emptyMetadata(),
        nextChoices,
        index === undefined && restoreFocus,
      );
      if (index !== undefined && nextImages.length === 0) {
        focusAfterRemoval.current = null;
        focusAfterClose.current = true;
        setModal(null);
      }
      return true;
    } catch (reason) {
      focusAfterRemoval.current = null;
      setError(`Could not update the local comparison: ${(reason as Error).message}`);
      return false;
    } finally {
      setLoading(false);
    }
  };
  const closeManageImages = () => {
    if (loading) return;
    focusAfterClose.current = true;
    setModal(null);
  };
  const closeAndroidModal = useEffectEvent(() => {
    if (modal === 'upload') closeManageImages();
    else if (modal === 'alignment') closeAlignment();
    else if (modal === 'help' || modal === 'upload-help') closeHelp();
    else if (modal === 'upload-privacy') closePrivacy();
    else if (modal === 'formats' || modal === 'upload-formats') closeFormats();
    else setModal(null);
  });
  useEffect(() => {
    if (!android) return;
    // Intercept transient controls and fullscreen navigation; leave root predictive back to Android.
    void android.app.toggleBackButtonHandler({
      enabled:
        Boolean(modal) ||
        loading ||
        phonePopovers.length > 0 ||
        minimalist ||
        (compactLayout && imagePanelOpen),
    });
    const listener = android.app.addListener('backButton', () => {
      if (loading) return;
      const openPopover = [...phonePopovers]
        .reverse()
        .map((id) => document.getElementById(id))
        .find((element) => element?.matches(':popover-open'));
      if (openPopover) openPopover.hidePopover();
      else if (modal) closeAndroidModal();
      else if (minimalist) void onSetMinimalist?.(false);
      else if (compactLayout && imagePanelOpen) setImagePanelOpen(false);
    });
    return () => {
      void listener.then((handle) => handle.remove());
    };
  }, [
    android,
    modal,
    loading,
    phonePopovers,
    minimalist,
    onSetMinimalist,
    compactLayout,
    imagePanelOpen,
  ]);

  const requestFiles = (action: UploadAction, source: AndroidImageSource = androidImageSource) => {
    if (android) {
      const replacingAll = action.kind === 'all' || readOnly;
      setAndroidImageSource(source);
      setLoading(true);
      setError('');
      void android
        .pickOriginals(
          replacingAll ? MAX_IMAGES : action.kind === 'one' ? 1 : MAX_IMAGES - images.length,
          1,
          source,
        )
        .then((selected) => upload(selected, action))
        .catch((reason) => setError(reason.message || 'Could not import the selected originals.'))
        .finally(() => setLoading(false));
      return;
    }
    uploadAction.current = action;
    fileInput.current!.multiple = action.kind !== 'one';
    fileInput.current!.value = '';
    fileInput.current!.click();
  };
  const upload = async (files: File[] | LocalImage[], action: UploadAction) => {
    if (!files.length) return;
    setError('');
    const replacingAll = action.kind === 'all' || readOnly;
    const maximum = replacingAll
      ? MAX_IMAGES
      : action.kind === 'one'
        ? 1
        : MAX_IMAGES - images.length;
    if (files.length > maximum) {
      if (android) {
        (files as LocalImage[]).forEach((image) => {
          if (image.url.startsWith('blob:')) URL.revokeObjectURL(image.url);
        });
        await android.discardOriginals(files as LocalImage[]);
      }
      setError(
        replacingAll
          ? `Select up to ${MAX_IMAGES} images.`
          : action.kind === 'one'
            ? 'Choose one replacement image.'
            : maximum === 0
              ? `A session can contain up to ${MAX_IMAGES} images. Remove an image to add another.`
              : `You can add up to ${maximum} more ${maximum === 1 ? 'image' : 'images'} (up to ${MAX_IMAGES} total).`,
      );
      return;
    }

    if (webSession && !requestedPersistence.current) {
      requestedPersistence.current = true;
      void requestPersistentStorage();
    }
    setLoading(true);
    const loaded: LocalImage[] = [];
    try {
      if (android) loaded.push(...(files as LocalImage[]));
      else {
        const results = await Promise.allSettled((files as File[]).map(loadImage));
        for (const result of results) if (result.status === 'fulfilled') loaded.push(result.value);
        const failure = results.find((result) => result.status === 'rejected');
        if (failure) throw failure.reason;
      }
      const nextImages = replacingAll
        ? loaded
        : action.kind === 'one'
          ? images.map((image, i) => (i === action.index ? loaded[0] : image))
          : [...images, ...loaded];
      const nextChoices = replacingAll ? noChoices : retainChoices(alignmentChoices, nextImages);
      const oldA = images[config.selected[0]] ?? images[0] ?? null;
      const nextConfig = replacingAll
        ? selectImages(
            initialConfig,
            nextImages,
            nextImages.length >= 2 ? initialConfig.selected : [0, 0],
            nextChoices,
            true,
            true,
            null,
          )
        : images.length < 2
          ? selectImages(
              config,
              nextImages,
              nextImages.length >= 2 ? [0, 1] : [0, 0],
              nextChoices,
              true,
              true,
              oldA,
            )
          : action.kind === 'one'
            ? replaceOneImageConfig(
                config,
                images,
                nextImages,
                action.index,
                nextChoices,
                multiPaneAllowed,
              )
            : config;
      const nextMetadata = maybePopulateSessionMetadata(
        replacingAll ? emptyMetadata() : metadata,
        getEmbeddedSessionMetadata(loaded),
      );
      await commitImages(nextImages, nextConfig, nextMetadata, nextChoices);
      if (replacingAll) {
        setReadOnly(false);
        history.replaceState(null, '', `${location.pathname}${location.search}`);
        setRoute('');
        document.title = 'Upscale Compare — Image quality, side by side';
      }
      if (readOnly) setModal(null);
    } catch (reason) {
      if (android) {
        loaded.forEach((image) => {
          if (image.url.startsWith('blob:')) URL.revokeObjectURL(image.url);
        });
        await android.discardOriginals(loaded);
      } else loaded.forEach((image) => URL.revokeObjectURL(image.url));
      setError((reason as Error).message);
    } finally {
      if (!android) setLoading(false);
    }
  };
  const editLabel = (index: number, label: string) => {
    setImages((previous) =>
      previous.map((image, i) => (i === index ? { ...image, label } : image)),
    );
    setPublished(undefined);
  };
  const labelEditor = (image: LocalImage, index: number, name: string, disabled = false) => (
    <input
      aria-label={name}
      value={image.label}
      maxLength={120}
      placeholder="Screenshot label"
      disabled={disabled}
      onChange={(event) => editLabel(index, event.target.value)}
      onBlur={(event) => {
        if (!event.currentTarget.value.trim()) editLabel(index, defaultLabel(image));
      }}
    />
  );
  const select = useCallback(
    (slot: number, index: number | 'next' | 'previous') =>
      setConfig((previous) => {
        if (images.length < 2) return previous;
        const slots = activeSlotsFor(previous, images.length, multiPaneAllowed);
        const current = slots[slot] ?? previous.selected[slot as 0 | 1];
        if (current === undefined) return previous;
        const nextIndex =
          typeof index === 'number'
            ? index
            : (current + (index === 'next' ? 1 : -1) + images.length) % images.length;
        return selectMultiPaneSlot(
          previous,
          images,
          slot,
          nextIndex,
          alignmentChoices,
          multiPaneAllowed,
          typeof index === 'number',
        );
      }),
    [images, alignmentChoices, multiPaneAllowed],
  );
  const setSidePanes = useCallback(
    (count: number) =>
      setConfig((previous) => setSidePanesConfig(previous, images, count, alignmentChoices)),
    [images, alignmentChoices],
  );
  const swap = useCallback(
    () =>
      setConfig((previous) => {
        if (images.length < 2) return previous;
        return selectMultiPaneSlot(
          previous,
          images,
          0,
          previous.selected[1],
          alignmentChoices,
          multiPaneAllowed,
          false,
        );
      }),
    [images, alignmentChoices, multiPaneAllowed],
  );
  const hasImages = images.length >= 1;
  const canCompare = images.length >= 2;
  const activeSlots = activeSlotsFor(config, images.length, multiPaneAllowed);
  const activeImages = activeSlots.map((index) => images[index]).filter(Boolean);
  const isMultiPaneSide = multiPaneAllowed && config.mode === 'side' && activeSlots.length >= 3;
  const isDesktopMultiPaneBar =
    desktopMultiPaneAllowed && config.mode === 'side' && activeSlots.length >= 3;
  const canSelectSidePanes = multiPaneAllowed && images.length >= 3 && config.mode === 'side';
  const maxSidePanes = Math.min(images.length, MAX_SIDE_PANES);
  const currentSidePanes = activePaneCountFor(config, images.length, true);
  const paneChoices = Array.from(
    { length: Math.max(0, maxSidePanes - MIN_SIDE_PANES + 1) },
    (_, i) => {
      const value = MIN_SIDE_PANES + i;
      return { value, label: `${value} panes` };
    },
  );
  const pair = imagePair(images, config.selected);
  const [imageA, imageB] = config.selected.map((index) => images[index]);
  const choice = choiceFor(alignmentChoices, pair);
  const alignment = choice?.mode ?? 'original';
  const mismatch = firstMismatchedActiveSlot(images, activeSlots);
  const shouldAskAlignment = Boolean(pair && !choice && !readOnly && !route && mismatch);
  const setAlignment = (mode: AlignmentMode) => {
    if (!pair || choice?.mode === mode) return;
    setConfig((previous) => changeAlignmentMulti(previous, activeImages, alignment, mode));
    setAlignmentChoices([{ pair, mode }]);
  };
  const closeAlignment = (mode = alignment) => {
    setAlignment(mode);
    setModal(null);
  };
  const portraitPanelEdges =
    phonePortrait && !minimalist && (ANDROID_MODE || installedAndroidFullscreen);
  useLayoutEffect(() => {
    if (!portraitPanelEdges || !installedAndroidFullscreen) return;
    const theme = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]');
    if (!theme) return;
    const previous = theme.content;
    theme.content = getComputedStyle(document.documentElement)
      .getPropertyValue('--panel-background')
      .trim();
    return () => {
      theme.content = previous;
    };
  }, [portraitPanelEdges, installedAndroidFullscreen]);
  useLayoutEffect(() => {
    if (phonePortrait && hasImages && !minimalist && imagePanel.current)
      return observePortraitImagePanel?.(imagePanel.current);
  }, [phonePortrait, hasImages, minimalist, observePortraitImagePanel]);
  const phonePanel = useAnchoredPopover(
    'below',
    onPhonePopoverChange,
    phoneLandscape && hasImages && !minimalist,
  );
  const openAlignment = useEffectEvent(() => {
    if (phonePanel.isOpen()) phonePanel.dismiss(true);
    setModal('alignment');
  });
  useEffect(() => {
    if (shouldAskAlignment && !loading && !modal && !minimalist) openAlignment();
  }, [loading, modal, shouldAskAlignment, minimalist]);
  const imageChoices = images.map((image, value) => ({ value, label: image.label || image.name }));
  useLayoutEffect(() => {
    const row = headerControls.current;
    if (!phonePortrait || minimalist || !row) return;
    const update = () => {
      // The max-content size includes the actual labels, icons, and gaps.
      const available = row.getBoundingClientRect().width;
      row.dataset.measuring = '';
      const required = row.getBoundingClientRect().width;
      delete row.dataset.measuring;
      row.toggleAttribute('data-fit-icons', required <= available);
    };
    const observer = new ResizeObserver(update);
    update();
    observer.observe(row);
    document.fonts.addEventListener('loadingdone', update);
    return () => {
      observer.disconnect();
      document.fonts.removeEventListener('loadingdone', update);
      row.removeAttribute('data-fit-icons');
    };
  }, [phonePortrait, minimalist, hasImages]);
  const { sidePanes: _sidePanes, extraSelected: _extraSelected, ...publicConfig } = config;
  const manifest = {
    images: images.map((image) => ({ label: image.label, metadata: image.metadata })),
    metadata,
    config: alignment === 'original' ? publicConfig : { ...publicConfig, alignment },
  };
  const shareControl = localSharingTest && (
    <button
      onClick={() => setModal('share')}
      disabled={loading || !canCompare || images.some((image) => !image.label.trim())}
      title={
        !canCompare
          ? 'Add a second image before sharing.'
          : images.some((image) => !image.label.trim())
            ? 'Give each image a label before sharing.'
            : 'Create or copy a public comparison link'
      }
    >
      <Share2 size={16} />
      <span>Share Comparison</span>
    </button>
  );
  const publishedNotice = readOnly && (
    <div className="published-notice">
      <Check size={12} />
      {published?.deleted
        ? 'Deleted comparison · local preview'
        : 'Published comparison · read-only'}
      <span>Your zoom and image selection are local to this view.</span>
    </div>
  );
  return (
    <ModalCustomScrollbarContext.Provider value={true}>
      <div
        className={`app ${hasImages ? 'has-images' : ''}${ANDROID_MODE ? ' android-app' : ' web-app'} ${presentationClasses(presentation)}${className ? ` ${className}` : ''}${portraitPanelEdges ? ' portrait-panel-edges' : ''}`}
        onKeyDown={(event) => {
          if (
            compactWeb &&
            !phone &&
            imagePanelOpen &&
            !modal &&
            event.key === 'Escape' &&
            !document.querySelector('dialog[open]')
          ) {
            event.preventDefault();
            setImagePanelOpen(false);
            imagePanelToggle.current?.focus({ preventScroll: true });
          }
        }}
        onDragEnter={(event) => {
          if (ANDROID_MODE || !event.dataTransfer.types.includes('Files')) return;
          event.preventDefault();
          dragDepth.current++;
          setDragging(true);
        }}
        onDragOver={(event) => {
          if (event.dataTransfer.types.includes('Files')) event.preventDefault();
        }}
        onDragLeave={(event) => {
          event.preventDefault();
          dragDepth.current--;
          if (dragDepth.current <= 0) setDragging(false);
        }}
        onDrop={(event) => {
          event.preventDefault();
          if (ANDROID_MODE) return;
          dragDepth.current = 0;
          setDragging(false);
          if (!loading)
            void upload([...event.dataTransfer.files], {
              kind: (hasImages || managing) && !readOnly ? 'add' : 'all',
            });
        }}
      >
        <input
          className="sr-only"
          type="file"
          disabled={ANDROID_MODE}
          tabIndex={-1}
          accept={FILE_INPUT_ACCEPT}
          multiple
          ref={fileInput}
          data-testid="file-input"
          aria-label="Choose comparison images"
          onChange={(event) =>
            void upload([...(event.currentTarget.files || [])], uploadAction.current)
          }
        />
        <header className={`app-header${canSelectSidePanes ? ' has-panes-control' : ''}`}>
          <h1>
            <span className="brand-mark" aria-hidden="true">
              <span />
            </span>
            <span className="brand-name">Upscale Compare</span>
          </h1>
          {hasImages && (
            <div className="header-controls" ref={headerControls}>
              <div className="mode-controls">
                {!phonePortrait && <span className="eyebrow">MODE</span>}
                <div className="segmented" role="group" aria-label="Comparison mode">
                  <button
                    aria-label="Split Screen"
                    aria-pressed={config.mode === 'split'}
                    className={config.mode === 'split' ? 'active' : ''}
                    disabled={!canCompare}
                    onClick={() => setConfig((previous) => ({ ...previous, mode: 'split' }))}
                  >
                    <SplitSquareHorizontal size={16} aria-hidden="true" />
                    <span>Split Screen</span>
                  </button>
                  <button
                    aria-label="Side-by-Side"
                    aria-pressed={config.mode === 'side'}
                    className={config.mode === 'side' ? 'active' : ''}
                    disabled={!canCompare}
                    onClick={() => setConfig((previous) => ({ ...previous, mode: 'side' }))}
                  >
                    <Columns2 size={16} aria-hidden="true" />
                    <span>Side-by-Side</span>
                  </button>
                </div>
                {canSelectSidePanes &&
                  (mobileLandscapeMultiPane ? (
                    <div
                      className="pane-controls pane-controls-compact"
                      data-testid="panes-control"
                    >
                      <div
                        className="segmented pane-stepper pane-stepper-compact"
                        role="group"
                        aria-label="Side-by-side panes"
                      >
                        <ChoiceMenu<number>
                          label="Side-by-side panes"
                          menuLabel="Side-by-side pane count"
                          value={
                            <>
                              <Columns3
                                size={14}
                                className="pane-compact-icon"
                                aria-hidden="true"
                              />
                              <span className="pane-count-number">{currentSidePanes}</span>
                              <span className="pane-count-word">panes</span>
                            </>
                          }
                          choices={paneChoices}
                          selected={currentSidePanes}
                          triggerClass={`pane-count-trigger pane-count-trigger-compact${currentSidePanes > MIN_SIDE_PANES ? ' active' : ''}`}
                          menuClass="pane-count-menu"
                          placement="below"
                          onSelect={setSidePanes}
                          onOpenChange={onPhonePopoverChange}
                          focusOnPointer
                          customScrollbar
                        />
                      </div>
                    </div>
                  ) : (
                    <div className="pane-controls" data-testid="panes-control">
                      <span className="eyebrow pane-eyebrow">PANES</span>
                      <div
                        className="segmented pane-stepper"
                        role="group"
                        aria-label="Side-by-side panes"
                      >
                        <button
                          type="button"
                          className="pane-step-button"
                          aria-label="Fewer panes"
                          title="Fewer side-by-side panes"
                          disabled={currentSidePanes <= MIN_SIDE_PANES}
                          onClick={() => setSidePanes(currentSidePanes - 1)}
                        >
                          <Minus size={13} aria-hidden="true" />
                        </button>
                        <ChoiceMenu<number>
                          label="Side-by-side panes"
                          menuLabel="Side-by-side pane count"
                          value={`${currentSidePanes} panes`}
                          choices={paneChoices}
                          selected={currentSidePanes}
                          triggerClass={`pane-count-trigger${currentSidePanes > MIN_SIDE_PANES ? ' active' : ''}`}
                          menuClass="pane-count-menu"
                          placement="below"
                          onSelect={setSidePanes}
                          focusOnPointer
                          customScrollbar
                        />
                        <button
                          type="button"
                          className="pane-step-button"
                          aria-label="More panes"
                          title="More side-by-side panes"
                          disabled={currentSidePanes >= maxSidePanes}
                          onClick={() => setSidePanes(currentSidePanes + 1)}
                        >
                          <Plus size={13} aria-hidden="true" />
                        </button>
                      </div>
                    </div>
                  ))}
              </div>
              <div className="header-actions">
                {(phoneLandscape || (!phone && presentation.edgeToEdge)) && (
                  <button
                    {...(phoneLandscape
                      ? {
                          ...phonePanel.triggerProps,
                          onClick: (event: React.MouseEvent) => {
                            if (event.detail === 0 && !phonePanel.isOpen())
                              phonePanel.focusWhenOpen((popup) =>
                                popup.querySelector('button')?.focus(),
                              );
                          },
                        }
                      : {
                          ref: imagePanelToggle,
                          'aria-expanded': compactLayout && imagePanelOpen,
                          'aria-controls': 'image-controls',
                          onClick: () => setImagePanelOpen((open) => !open),
                        })}
                    className="images-toggle"
                    aria-label="Image controls"
                  >
                    <ChevronDown size={17} />
                    <span>Images</span>
                  </button>
                )}
                {!compactWeb && shareControl}
                {showWindowsDownload && (
                  <button
                    type="button"
                    className="windows-download-button"
                    onClick={() => setModal('windows')}
                  >
                    <Download size={16} aria-hidden="true" />
                    <span>Download for Windows</span>
                  </button>
                )}
                <button
                  ref={manageTrigger}
                  className="primary"
                  aria-label="Manage Images"
                  onClick={() => setModal('upload')}
                  disabled={loading}
                >
                  <ImagePlus size={17} aria-hidden="true" />
                  <span>Manage Images</span>
                </button>
              </div>
            </div>
          )}
        </header>
        {hasImages ? (
          <main className="comparison-layout">
            <Viewer
              presentation={presentation}
              multiPaneAllowed={multiPaneAllowed}
              fullscreenOverride={onSetMinimalist ? minimalist : undefined}
              onToggleFullscreen={onSetMinimalist ? () => onSetMinimalist(!minimalist) : undefined}
              renderFullscreenControl={renderFullscreenControl}
              minimalistExitLabel={minimalistExitLabel}
              onImageError={
                ANDROID_MODE
                  ? () =>
                      setError(
                        'The original could not be displayed. The file may be damaged or WebView may have run out of image memory. Original bytes have not been changed.',
                      )
                  : undefined
              }
              images={images}
              config={config}
              alignment={alignment}
              onChange={updateConfig}
              onSwap={swap}
              onCycleImage={(direction) => select(0, direction)}
              onMetadata={details}
              onHelp={help}
              onPhonePopoverChange={onPhonePopoverChange}
            />
            {(!phone || !minimalist) &&
              (isDesktopMultiPaneBar ? (
                <div
                  id="image-controls"
                  ref={imagePanel}
                  className="image-selection-bar desktop-image-controls multi-pane-bar"
                  data-pane-count={activeSlots.length}
                  style={{ '--pane-count': activeSlots.length } as CSSProperties}
                >
                  {activeSlots.map((index, slot) => {
                    const letter = slotLabel(slot);
                    const image = images[index];
                    const format = image.type.split('/')[1]?.toUpperCase() ?? '';
                    const fullMeta = `${image.width} × ${image.height} · ${formatBytes(image.size)}${format ? ` · ${format}` : ''}`;
                    return (
                      <div className={`image-selector multi-pane-slot selector-${slot}`} key={slot}>
                        <span className={`slot-letter slot-${slot}`}>{letter}</span>
                        <div className="image-selector-fields">
                          <DesktopImageName
                            slot={letter}
                            imageUrl={image.url}
                            label={image.label || image.name}
                            choices={imageChoices}
                            selected={index}
                            onSelect={(value) => select(slot, value)}
                            onRename={
                              readOnly
                                ? undefined
                                : (draft) => {
                                    const label = draft.trim() ? draft : defaultLabel(image);
                                    if (label !== image.label) editLabel(index, label);
                                  }
                            }
                            compact
                          />
                          <span className="file-info" title={fullMeta}>
                            {image.width} × {image.height}
                            <span>
                              {' '}
                              · {formatBytes(image.size)}
                              {format ? ` · ${format}` : ''}
                            </span>
                          </span>
                        </div>
                      </div>
                    );
                  })}
                </div>
              ) : (
                (() => {
                  const panelSlotCount = isMultiPaneSide ? activeSlots.length : 2;
                  const showSwap = !isMultiPaneSide;
                  const panelItems = (
                    <>
                      {Array.from({ length: panelSlotCount }, (_, slot) => {
                        const letter = slotLabel(slot);
                        if (slot === 1 && !canCompare) {
                          if (phone) {
                            return (
                              <div className="phone-image-slot selector-1" key={slot}>
                                <button
                                  type="button"
                                  className="phone-image-trigger phone-quick-add"
                                  disabled={loading}
                                  onClick={() => {
                                    if (phoneLandscape && phonePanel.isOpen()) phonePanel.dismiss();
                                    requestFiles({ kind: 'add' });
                                  }}
                                >
                                  <span className="slot-letter slot-1" aria-hidden="true">
                                    B
                                  </span>
                                  <span className="phone-quick-add-label">
                                    <Plus size={14} aria-hidden="true" />
                                    <span>Add image</span>
                                  </span>
                                </button>
                              </div>
                            );
                          }
                          return (
                            <div className="image-selector selector-1 slot-add" key={slot}>
                              <span className="slot-letter slot-1" aria-hidden="true">
                                B
                              </span>
                              <button
                                type="button"
                                className="quick-add-button"
                                disabled={loading}
                                onClick={() => requestFiles({ kind: 'add' })}
                              >
                                <Plus size={15} aria-hidden="true" />
                                <span>Add image</span>
                              </button>
                            </div>
                          );
                        }
                        const index = isMultiPaneSide ? activeSlots[slot] : config.selected[slot];
                        const image = images[index];
                        if (phone) {
                          return (
                            <div className={`phone-image-slot selector-${slot}`} key={slot}>
                              <ChoiceMenu
                                label={`Select image ${letter}`}
                                menuLabel={`Image ${letter} screenshots`}
                                value={
                                  <>
                                    <span className="phone-image-label">
                                      {image.label || image.name}
                                    </span>
                                    <span className="file-info">
                                      {image.width} × {image.height}
                                    </span>
                                  </>
                                }
                                badge={
                                  <span className={`slot-letter slot-${slot}`} aria-hidden="true">
                                    {letter}
                                  </span>
                                }
                                choices={imageChoices}
                                selected={index}
                                triggerClass="phone-image-trigger"
                                menuClass="phone-image-choices"
                                onSelect={(nextIndex) => select(slot, nextIndex)}
                                onOpenChange={onPhonePopoverChange}
                                customScrollbar
                              />
                            </div>
                          );
                        }
                        return (
                          <div className={`image-selector selector-${slot}`} key={slot}>
                            <span className={`slot-letter slot-${slot}`}>{letter}</span>
                            <div className="image-selector-fields">
                              {desktopImageControls ? (
                                <DesktopImageName
                                  slot={letter}
                                  imageUrl={image.url}
                                  label={image.label || image.name}
                                  choices={imageChoices}
                                  selected={index}
                                  onSelect={(value) => select(slot, value)}
                                  onRename={
                                    readOnly
                                      ? undefined
                                      : (draft) => {
                                          const label = draft.trim() ? draft : defaultLabel(image);
                                          if (label !== image.label) editLabel(index, label);
                                        }
                                  }
                                />
                              ) : (
                                <label className="select-image">
                                  <span className="sr-only">Image {letter}</span>
                                  <select
                                    aria-label={`Select image ${letter}`}
                                    value={index}
                                    onChange={(event) => select(slot, Number(event.target.value))}
                                  >
                                    {images.map((item, i) => (
                                      <option value={i} key={i}>
                                        {item.label || item.name}
                                      </option>
                                    ))}
                                  </select>
                                  <ChevronDown size={13} />
                                </label>
                              )}
                              <span className="file-info">
                                {image.width} × {image.height}
                                <span>
                                  {' '}
                                  · {formatBytes(image.size)} ·{' '}
                                  {image.type.split('/')[1].toUpperCase()}
                                </span>
                              </span>
                            </div>
                            {!desktopImageControls && !readOnly && (
                              <label className="rename-label" title="Customize screenshot label">
                                <Pencil size={13} />
                                {labelEditor(image, index, `Label for image ${letter}`)}
                              </label>
                            )}
                          </div>
                        );
                      })}
                      {showSwap && (
                        <button
                          className="swap-button icon-button"
                          aria-label="Swap images"
                          title={canCompare ? 'Swap A and B (X)' : 'Add a second image to swap'}
                          disabled={!canCompare}
                          onClick={swap}
                        >
                          <ArrowLeftRight size={16} />
                          {phoneLandscape && <span>Swap images</span>}
                        </button>
                      )}
                      {compactWeb && (localSharingTest || publishedNotice) && (
                        <div className="image-panel-publication">
                          {shareControl}
                          {publishedNotice}
                        </div>
                      )}
                    </>
                  );

                  return (
                    <div
                      key={phone ?? 'default'}
                      {...(phoneLandscape
                        ? {
                            ...phonePanel.popupProps,
                            role: 'group',
                            'aria-label': 'Image controls',
                          }
                        : { id: 'image-controls', ref: imagePanel })}
                      data-pane-count={isMultiPaneSide ? activeSlots.length : undefined}
                      className={`image-selection-bar${
                        phoneLandscape
                          ? ' anchored-popover phone-images-popover phone-images-popover-scrollable'
                          : phonePortrait
                            ? ' phone-image-controls'
                            : imagePanelOpen
                              ? ` image-panel-open${isMultiPaneSide ? ' compact-multi-pane-panel' : ''}`
                              : ''
                      }${desktopImageControls ? ' desktop-image-controls' : ''}`}
                    >
                      {phoneLandscape ? (
                        <CustomScrollArea
                          customScrollbar
                          className="phone-images-list"
                          shellClassName="phone-images-scroll-shell"
                          scrollbarTestId="images-panel-scrollbar"
                          thumbTestId="images-panel-scrollbar-thumb"
                        >
                          {panelItems}
                        </CustomScrollArea>
                      ) : (
                        panelItems
                      )}
                    </div>
                  );
                })()
              ))}
            {!compactWeb && publishedNotice}
          </main>
        ) : !managing ? (
          <main className="landing">
            <div className="upload-center">
              <button
                ref={manageTrigger}
                className="primary upload-hero"
                onClick={() => requestFiles({ kind: 'all' }, 'photos')}
                disabled={loading}
              >
                <Upload size={23} strokeWidth={1.6} />
                Upload Images
              </button>
              <p>
                {ANDROID_MODE ? (
                  <>
                    Choose up to {MAX_IMAGES} screenshots to compare
                    <br />
                    <button
                      className="text-button"
                      disabled={loading}
                      onClick={() => requestFiles({ kind: 'all' }, 'files')}
                    >
                      Browse files instead
                    </button>
                  </>
                ) : (
                  `Drop up to ${MAX_IMAGES} screenshots here to compare`
                )}
              </p>
              <span className="landing-hint">
                Original quality ·{' '}
                <button
                  type="button"
                  className="text-button landing-formats-link"
                  onClick={() => setModal('formats')}
                >
                  Supported formats
                </button>
                {!ANDROID_MODE && phone && ' · Images stay in this browser'}
              </span>
            </div>
            <footer className="landing-footer">
              {!ANDROID_MODE && !phone && (
                <button className="text-button" onClick={() => setModal('privacy')}>
                  Your images stay in this browser.
                </button>
              )}
              {phone && (
                <button ref={phoneHelpButton} className="text-button phone-help" onClick={help}>
                  Help &amp; About
                </button>
              )}
              <a href={SOURCE} target="_blank" rel="noreferrer">
                <Github size={14} />
                Open source · AGPL-3.0
              </a>
            </footer>
          </main>
        ) : null}
        {localSharingTest && pendingCount > 0 && (
          <aside className="recovery-notice">
            <button onClick={() => setModal('recovery')}>
              Recover publication ({pendingCount})
            </button>
          </aside>
        )}
        {modal === 'recovery' && localSharingTest && (
          <PublicationRecoveryDialog onClose={() => setModal(null)} />
        )}
        {loading && !managing && (
          <div className="loading-indicator" role="status">
            <LoaderCircle size={17} className="spinner" />
            {route ? 'Opening comparison…' : 'Loading original images…'}
          </div>
        )}
        {error && !managing && (
          <div className="toast" role="alert">
            <span>{error}</span>
            <button className="icon-button" aria-label="Dismiss error" onClick={() => setError('')}>
              <X size={16} />
            </button>
          </div>
        )}
        {storageError && !managing && !error && (
          <div className="toast storage-toast" role="alert">
            <span>{storageError}</span>
            <button
              className="icon-button"
              aria-label="Dismiss error"
              onClick={() => setStorageError('')}
            >
              <X size={16} />
            </button>
          </div>
        )}
        {dragging && (
          <div className="drop-overlay">
            <Upload size={35} />
            <h2>Drop your screenshots</h2>
            <p>
              {(hasImages || managing) && !readOnly
                ? `Add images to this comparison · Up to ${MAX_IMAGES} total`
                : `Up to ${MAX_IMAGES} images · ${SUPPORTED_FORMATS_LIST}`}
            </p>
          </div>
        )}
        {managing &&
          (() => {
            const landscapeManage = phoneLandscape && !readOnly;
            const manageIntro = (
              <div className="manage-intro">
                <p className="muted">
                  {readOnly
                    ? `Choose up to ${MAX_IMAGES} screenshots to start a new local comparison.`
                    : ANDROID_MODE
                      ? 'Originals are stored privately on this device.'
                      : 'Files stay in your browser.'}
                </p>
                {phone && (
                  <button
                    ref={phoneHelpButton}
                    className="text-button phone-help"
                    onClick={() => setModal('upload-help')}
                    disabled={loading}
                  >
                    Help &amp; About
                  </button>
                )}
              </div>
            );
            const manageFooter = (
              <div className="manage-images-footer">
                <p className="muted small">
                  Up to {MAX_IMAGES} images ·{' '}
                  <button
                    ref={manageFormatsButton}
                    type="button"
                    className="text-button landing-formats-link"
                    onClick={() => setModal('upload-formats')}
                  >
                    Supported formats
                  </button>{' '}
                  {ANDROID_MODE
                    ? '· Provisional 256 MiB per image · 36 MP · 1 GiB per session'
                    : '· 20 MB per image · 36 MP per image'}
                </p>
                {loading && (
                  <p className="muted" role="status">
                    Updating images…
                  </p>
                )}
                {error && (
                  <p className="error" role="alert">
                    {error}
                  </p>
                )}
                {storageError && !error && (
                  <p className="error" role="alert">
                    {storageError}
                  </p>
                )}
                <div className="modal-actions">
                  {!readOnly && (
                    <button
                      disabled={loading || images.length === 0}
                      onClick={() => void removeImages()}
                    >
                      Clear comparison
                    </button>
                  )}
                  <button
                    className={readOnly ? 'primary' : undefined}
                    disabled={loading}
                    onClick={() => requestFiles({ kind: 'all' })}
                  >
                    {readOnly ? 'Upload Images' : 'Replace all images'}
                  </button>
                  {!readOnly && (
                    <button
                      ref={addImagesButton}
                      className="primary"
                      disabled={loading || images.length >= MAX_IMAGES}
                      onClick={() => requestFiles({ kind: 'add' })}
                    >
                      <ImagePlus size={16} />
                      Add images
                    </button>
                  )}
                </div>
              </div>
            );
            return (
              <Modal
                title={readOnly ? 'Start your own comparison' : 'Your images'}
                onClose={closeManageImages}
                busy={loading}
                className="manage-images-modal"
                headerContent={landscapeManage ? manageIntro : undefined}
                scrollable={false}
              >
                <div className="manage-images-body">
                  <div className="manage-images-controls">
                    {!landscapeManage && manageIntro}
                    {(pair || images.length === 1) && (
                      <AlignmentOptions
                        mode={alignment}
                        onSelect={setAlignment}
                        disabled={loading || !pair}
                      />
                    )}
                    {ANDROID_MODE && (
                      <div className="android-source-field">
                        <span className="android-source-label" aria-hidden="true">
                          Image source
                        </span>
                        <ChoiceMenu<AndroidImageSource>
                          label="Image source"
                          menuLabel="Image source options"
                          value={
                            ANDROID_IMAGE_SOURCES.find((item) => item.value === androidImageSource)
                              ?.label ?? ANDROID_IMAGE_SOURCES[0].label
                          }
                          choices={ANDROID_IMAGE_SOURCES}
                          selected={androidImageSource}
                          triggerClass="android-source-trigger"
                          menuClass="android-source-menu"
                          placement="below"
                          disabled={loading}
                          onSelect={setAndroidImageSource}
                          onOpenChange={onPhonePopoverChange}
                        />
                      </div>
                    )}
                    {landscapeManage && manageFooter}
                  </div>
                  {!readOnly && (
                    <ScrollableUploadList listRef={uploadList} customScrollbar>
                      {images.length === 0 && (
                        <p className="muted">No images in this comparison.</p>
                      )}
                      {images.map((image, index) => (
                        <div className="upload-list-item" key={image.url}>
                          {android ? (
                            <AndroidThumbnail
                              id={(image as AndroidImage).id}
                              load={android.loadAndroidThumbnail}
                              fallbackUrl={image.url.startsWith('blob:') ? image.url : undefined}
                            />
                          ) : (
                            <img src={image.url} alt="" />
                          )}
                          <div>
                            {phone ? (
                              labelEditor(image, index, `Label for ${image.name}`, loading)
                            ) : (
                              <b>{image.label}</b>
                            )}
                            <span className="muted">
                              {image.width} × {image.height} · {formatBytes(image.size)}
                              {image.type.includes('/')
                                ? ` · ${image.type.split('/')[1].toUpperCase()}`
                                : ''}
                            </span>
                          </div>
                          <button
                            disabled={loading}
                            onClick={() => requestFiles({ kind: 'one', index })}
                          >
                            Replace
                          </button>
                          <button
                            className="icon-button"
                            aria-label={`Remove image ${image.name}`}
                            disabled={loading}
                            onClick={() => void removeImages(index)}
                          >
                            <X size={16} />
                          </button>
                        </div>
                      ))}
                    </ScrollableUploadList>
                  )}
                </div>
                {!landscapeManage && manageFooter}
              </Modal>
            );
          })()}
        {modal === 'alignment' && pair && (
          <AlignmentDialog
            key={pair.join(':')}
            a={mismatch?.a ?? imageA}
            b={mismatch?.other ?? imageB}
            otherLabel={mismatch ? slotLabel(mismatch.slot) : 'B'}
            mode={alignment}
            onApply={closeAlignment}
            onClose={() => closeAlignment()}
          />
        )}
        {modal === 'metadata' && (
          <MetadataEditor
            images={images}
            activeSlots={activeSlots}
            metadata={metadata}
            readOnly={readOnly}
            onClose={() => setModal(null)}
            onSave={(nextMetadata, nextImages) => {
              setMetadata(nextMetadata);
              setImages(nextImages);
              setPublished(undefined);
              setModal(null);
            }}
          />
        )}
        {modal === 'share' && localSharingTest && (
          <ShareDialog
            images={images}
            manifest={manifest}
            existing={
              readOnly || publishedSnapshot === JSON.stringify(manifest) ? published : undefined
            }
            readOnly={readOnly}
            onDeleted={() =>
              setPublished((previous) => (previous ? { ...previous, deleted: true } : previous))
            }
            onPublished={(value) => {
              setPublished(value);
              setPublishedSnapshot(JSON.stringify(manifest));
            }}
            onClose={() => setModal(null)}
          />
        )}
        {(modal === 'help' || modal === 'upload-help') && (
          <Modal
            title="A closer look at every pixel"
            onClose={closeHelp}
            footer={
              <div className="modal-actions">
                <a className="text-link" href={SOURCE} target="_blank" rel="noreferrer">
                  Source code · AGPL-3.0 ↗
                </a>
                <button onClick={() => setModal(manageHelpOpen ? 'upload-privacy' : 'privacy')}>
                  Privacy
                </button>
                <button className="primary" onClick={closeHelp}>
                  Got it
                </button>
              </div>
            }
          >
            <p className="muted">
              {ANDROID_MODE
                ? 'Drag with one finger to pan and pinch with two to zoom.'
                : 'Drag the image to pan. Scroll to zoom at the cursor. On touchscreens, drag with one finger and pinch with two.'}
            </p>
            {!ANDROID_MODE && (
              <dl className="shortcuts">
                <dt>0</dt>
                <dd>Fit the complete images</dd>
                <dt>1 / 2 / 4</dt>
                <dd>100% / 200% / 400% source-pixel zoom</dd>
                <dt>+ / −</dt>
                <dd>Zoom in / out</dd>
                <dt>Arrow keys</dt>
                <dd>Pan the images</dd>
                <dt>S / V</dt>
                <dd>Split Screen / Side-by-Side</dd>
                <dt>X</dt>
                <dd>Swap image A and B</dd>
                <dt>[ / ]</dt>
                <dd>Previous / next image for A</dd>
                <dt>F</dt>
                <dd>Toggle fullscreen</dd>
                <dt>?</dt>
                <dd>Show this guide</dd>
              </dl>
            )}
            <p className="muted small">
              At 100%, one source pixel of image A maps to one physical display pixel. In Original
              Size this also applies to the other images. Match Width and Match Height scale other
              images proportionally to A and keep the same top-left origin. Fit adapts to your
              window. Browser color management may affect displayed colors; HDR inspection is not
              supported.
            </p>
            {__WEB_PWA__ && <InstallationHelp />}
            {!ANDROID_MODE && !__WEB_PWA__ && webCommitLabel(__APP_RELEASE__) && (
              <p className="muted small">{webCommitLabel(__APP_RELEASE__)}</p>
            )}
            {ANDROID_MODE && phone && !__WEB_PWA__ && (
              <p className="muted small">Build {__APP_RELEASE__}</p>
            )}
            <p className="muted small">
              <a
                href={`${import.meta.env.BASE_URL}third-party-licenses.txt`}
                target="_blank"
                rel="noreferrer"
              >
                Third-party licenses ↗
              </a>
            </p>
          </Modal>
        )}
        <GestureDiagnostics />
        {(modal === 'privacy' || modal === 'upload-privacy') && (
          <Modal
            title="Your images, your choice"
            onClose={closePrivacy}
            footer={
              <div className="modal-actions">
                <a
                  className="text-link"
                  href={`${SOURCE}/blob/main/docs/PRIVACY.md`}
                  target="_blank"
                  rel="noreferrer"
                >
                  Privacy documentation ↗
                </a>
                <button className="primary" onClick={closePrivacy}>
                  Close
                </button>
              </div>
            }
          >
            <div className="privacy-copy">
              <h3>Compare privately</h3>
              <p>
                {ANDROID_MODE
                  ? 'Original images are copied without recompression into private device storage. The current comparison is restored after restarting. Clear comparison removes its stored originals. App data is excluded from Android backup.'
                  : 'Original images, labels, and comparison details are saved in this browser to reopen the last comparison. They are never uploaded automatically. Use Clear comparison to remove the saved files and session. Your browser may clear this storage.'}
              </p>
              {ANDROID_MODE ? (
                <p>Files available only in cloud storage cannot be imported offline.</p>
              ) : localSharingTest ? (
                <>
                  <h3>Share publicly</h3>
                  <p>
                    Publishing sends the unmodified files and comparison metadata to the configured
                    sharing service. Anyone with the link can view or download them. Files may
                    include embedded EXIF or other metadata.
                  </p>
                  <h3>Stay in control</h3>
                  <p>
                    A private key is saved in this browser before uploading. Recover publication can
                    check an interrupted attempt for 24 hours, even after refresh. Download a backup
                    and keep it private: clearing browser data removes saved keys. Deleted links
                    stop working, but copies already saved by other people cannot be removed.
                  </p>
                  <h3>Service protection</h3>
                  <p>
                    The sharing service temporarily stores hashed network identifiers to enforce
                    rate limits. Production publishing uses Cloudflare Turnstile. Hosting providers
                    may process connection logs under their own policies.
                  </p>
                  <p>
                    For abuse reports, contact the operator of your sharing service with the
                    comparison URL. This open-source project does not operate a hosted upload
                    service.
                  </p>
                </>
              ) : null}
            </div>
          </Modal>
        )}
        {(modal === 'formats' || modal === 'upload-formats') && (
          <Modal
            title="Supported formats"
            onClose={closeFormats}
            footer={
              <div className="modal-actions">
                <button className="primary" onClick={closeFormats}>
                  Close
                </button>
              </div>
            }
          >
            <div className="formats-modal">
              <h3>Image formats</h3>
              <ul className="format-chips" aria-label="Supported image formats">
                {SUPPORTED_IMAGE_FORMAT_NAMES.map((format) => (
                  <li className="format-chip" key={format}>
                    {format}
                  </li>
                ))}
              </ul>
              <h3>Limits</h3>
              <dl className="formats-limits">
                <dt>Comparison</dt>
                <dd>Up to {MAX_IMAGES} images</dd>
                <dt>File size</dt>
                <dd>
                  {ANDROID_MODE
                    ? 'Up to 256 MiB per image · 1 GiB per session'
                    : `Up to ${Math.round(MAX_FILE_BYTES / (1024 * 1024))} MB per image`}
                </dd>
                <dt>Resolution</dt>
                <dd>
                  Up to {Math.round(MAX_PIXELS / 1_000_000)} MP ·{' '}
                  {MAX_DIMENSION.toLocaleString('en-US')} px per side
                </dd>
              </dl>
              <h3>Original files &amp; decoding</h3>
              <p>
                Source files are kept read-only and are never modified or recompressed. PNG, JPEG,
                WebP, AVIF, and BMP use fast native decoding where supported; TIFF, HEIC, HEIF, and
                JXL are decoded locally on demand with EXIF orientation applied for 1:1 pixel
                inspection. PNG is recommended for lossless comparisons. Browser color management
                may affect displayed colors; HDR inspection is not supported.
              </p>
            </div>
          </Modal>
        )}
        {modal === 'windows' && showWindowsDownload && (
          <Modal
            title="Download for Windows"
            onClose={() => setModal(null)}
            footer={
              <div className="modal-actions">
                <button type="button" onClick={() => setModal(null)}>
                  Close
                </button>
                <a
                  className="button-link primary"
                  href={WINDOWS_RELEASES_URL}
                  target="_blank"
                  rel="noopener noreferrer"
                >
                  <span>Open Windows Releases</span>
                  <ExternalLink size={15} aria-hidden="true" />
                </a>
              </div>
            }
          >
            <div className="windows-modal">
              <p className="muted">
                A native Rust desktop edition for Windows 10/11 (x64), built for demanding local
                comparisons without WebView or Electron overhead.
              </p>
              <ul className="windows-highlights">
                <li>
                  <b>Single portable .exe</b> — no installation or background services required.
                </li>
                <li>
                  <b>Higher limits</b> — open larger files and high-resolution captures up to 64 MP.
                </li>
                <li>
                  <b>HDR .jxr &amp; faster native decoding</b> — built-in HDR-to-SDR tone mapping
                  for .jxr plus faster native decoding for HEIC, TIFF, and JXL.
                </li>
                <li>
                  <b>Local .json Export / Import</b> — save and reopen comparison sessions on disk.
                </li>
                <li>
                  <b>Watch Folder &amp; OptiScaler</b> — automatically import new screenshots with
                  optional OptiScaler auto-naming and upscaler metadata.
                </li>
                <li>
                  <b>High-refresh-rate rendering</b> — Direct3D 12 &amp; DirectComposition for
                  smooth panning and zooming.
                </li>
              </ul>
              <div className="windows-smartscreen-note">
                <p>
                  <b>Windows SmartScreen notice:</b> Releases are free, open-source builds created
                  automatically by GitHub Actions without a paid signing certificate. If Windows
                  shows a SmartScreen warning, choose <b>More info → Run anyway</b>, or verify the
                  file against <code>SHA256SUMS</code> on the release page.
                </p>
              </div>
              {!installedPwa && (
                <p className="muted small windows-pwa-note">
                  Prefer staying in the browser? You can also install Upscale Compare as an
                  offline-ready app (PWA) from your browser&apos;s address bar.
                </p>
              )}
            </div>
          </Modal>
        )}
      </div>
    </ModalCustomScrollbarContext.Provider>
  );
}
