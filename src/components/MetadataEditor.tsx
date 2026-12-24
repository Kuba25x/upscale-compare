import { useId, useState } from 'react';
import type { LocalImage, Metadata } from '../../shared/model';
import { imageMetadataSchema, metadataSchema, slotLabel } from '../../shared/model';
import { Modal } from './Modal';
import { detailsDisplayOrder } from '../lib/alignment';
import { formatBytes } from '../lib/images';

const IMAGE_METADATA_FIELDS = [
  { key: 'technology', label: 'Upscaling technology' },
  { key: 'input', label: 'Input' },
  { key: 'preset', label: 'Quality preset' },
  { key: 'renderingResolution', label: 'Rendering resolution' },
] as const;

export function MetadataEditor({
  images,
  activeSlots = [],
  metadata,
  readOnly,
  onSave,
  onClose,
}: {
  images: LocalImage[];
  activeSlots?: readonly number[];
  metadata: Metadata;
  readOnly: boolean;
  onSave: (metadata: Metadata, images: LocalImage[]) => void;
  onClose: () => void;
}) {
  const [draft, setDraft] = useState(metadata);
  const [screenshots, setScreenshots] = useState(images);
  const [error, setError] = useState('');
  const formId = useId();
  const orderedEntries = detailsDisplayOrder(screenshots.length, activeSlots);

  return (
    <Modal
      title="Comparison details"
      onClose={onClose}
      wide
      footer={
        <>
          {error && (
            <p role="alert" className="error">
              {error}
            </p>
          )}
          <div className="modal-actions">
            {readOnly ? (
              <button type="button" onClick={onClose}>
                Close
              </button>
            ) : (
              <>
                <button type="button" onClick={onClose}>
                  Cancel
                </button>
                <button className="primary" type="submit" form={formId}>
                  Save details
                </button>
              </>
            )}
          </div>
        </>
      }
    >
      <p className="muted">
        All fields are optional. Image dimensions are read from the original files.
      </p>
      <form
        id={formId}
        onSubmit={(event) => {
          event.preventDefault();
          const parsed = metadataSchema.safeParse(draft);
          if (
            !parsed.success ||
            screenshots.some((image) => !imageMetadataSchema.safeParse(image.metadata).success)
          ) {
            setError('Check the metadata values and remove control characters.');
            return;
          }
          onSave(parsed.data, screenshots);
        }}
      >
        <fieldset disabled={readOnly} className="form-fields">
          <div className="form-grid">
            <label>
              Game title
              <input
                maxLength={120}
                value={draft.game}
                onChange={(event) => setDraft({ ...draft, game: event.target.value })}
                placeholder="e.g. Cyberpunk 2077"
              />
            </label>
            <label>
              GPU / hardware
              <input
                maxLength={160}
                value={draft.gpu}
                onChange={(event) => setDraft({ ...draft, gpu: event.target.value })}
                placeholder="e.g. GeForce RTX 5080"
              />
            </label>
          </div>
          {orderedEntries.map(({ imageIndex, activeSlot }) => {
            const image = screenshots[imageIndex];
            const slotLetter = activeSlot !== null ? slotLabel(activeSlot) : null;
            return (
              <div
                className="metadata-image"
                key={image.id ?? imageIndex}
                data-image-index={imageIndex}
                data-slot={slotLetter ?? undefined}
              >
                <div className="metadata-image-heading">
                  <div className="metadata-image-title">
                    {slotLetter !== null && activeSlot !== null && (
                      <span
                        className={`slot-letter slot-${activeSlot} metadata-slot-badge`}
                        aria-label={`Slot ${slotLetter}`}
                      >
                        {slotLetter}
                      </span>
                    )}
                    <b>{image.label}</b>
                  </div>
                  <span className="muted">
                    {image.width} × {image.height} · {formatBytes(image.size)}
                    {image.type.includes('/') ? ` · ${image.type.split('/')[1].toUpperCase()}` : ''}
                  </span>
                </div>
                <div className="form-grid">
                  {IMAGE_METADATA_FIELDS.map(({ key, label }) => (
                    <label key={key}>
                      {label}
                      <input
                        maxLength={80}
                        value={image.metadata[key] ?? ''}
                        onChange={(event) =>
                          setScreenshots((previous) =>
                            previous.map((item, i) =>
                              i === imageIndex
                                ? {
                                    ...item,
                                    metadata: { ...item.metadata, [key]: event.target.value },
                                  }
                                : item,
                            ),
                          )
                        }
                      />
                    </label>
                  ))}
                </div>
              </div>
            );
          })}
          <label>
            Graphics settings
            <textarea
              maxLength={2000}
              rows={3}
              value={draft.settings}
              onChange={(event) => setDraft({ ...draft, settings: event.target.value })}
            />
          </label>
          <label>
            Description
            <textarea
              maxLength={2000}
              rows={3}
              value={draft.description}
              onChange={(event) => setDraft({ ...draft, description: event.target.value })}
            />
          </label>
        </fieldset>
      </form>
    </Modal>
  );
}
