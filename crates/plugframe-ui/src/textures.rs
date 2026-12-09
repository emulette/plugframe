//! What a renderer keeps of egui's textures beside the textures on the GPU: a copy of a texture's texels, as egui set
//! and patched it, from which the renderer makes the texture again where the GPU has none of it, as after the device
//! was lost or a texture could not be made.

use std::collections::HashMap;
use std::fmt::Display;

use egui::epaint::ImageDelta;
use egui::{TextureId, TextureOptions};

use crate::errors;

/// The bytes of a texel: egui's colour images are 8-bit RGBA.
pub(crate) const BYTES_PER_TEXEL: usize = 4;

/// A copy of a texture as egui set and patched it.
pub(crate) struct Kept {
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// Its texels, 4 bytes each, rows packed.
    pub(crate) texels: Vec<u8>,
    pub(crate) options: TextureOptions,
}

impl Kept {
    /// Writes the `width` × `height` texels `texels` over the copy's at `at`, as far as the copy reaches.
    fn patch(&mut self, at: [usize; 2], width: usize, height: usize, texels: &[u8]) {
        let [x, y] = at;
        let columns = width.min(self.width.saturating_sub(x));
        for row in 0..height.min(self.height.saturating_sub(y)) {
            let from = row * width * BYTES_PER_TEXEL;
            let to = ((y + row) * self.width + x) * BYTES_PER_TEXEL;
            let (Some(source), Some(target)) = (
                texels.get(from..from + columns * BYTES_PER_TEXEL),
                self.texels.get_mut(to..to + columns * BYTES_PER_TEXEL),
            ) else {
                return;
            };
            target.copy_from_slice(source);
        }
    }
}

/// Copies of textures, by egui's id for them.
#[derive(Default)]
pub(crate) struct Copies(HashMap<TextureId, Kept>);

impl Copies {
    /// Notes `delta` in the copy of texture `id`: a whole image is its copy from now on, and a patch goes onto the copy
    /// there is, if there is one.
    pub(crate) fn note(&mut self, id: TextureId, delta: &ImageDelta) {
        let [width, height] = delta.image.resolution();
        let egui::ImageData::Color(image) = &delta.image;
        match delta.pos {
            Some(at) => {
                if let Some(kept) = self.0.get_mut(&id) {
                    kept.patch(at, width, height, image.as_raw());
                }
            }
            // A copy of the image's size takes it in place, as a video's each frame.
            None => match self.0.get_mut(&id) {
                Some(kept)
                    if [kept.width, kept.height] == [width, height]
                        && kept.texels.len() == image.as_raw().len() =>
                {
                    kept.texels.copy_from_slice(image.as_raw());
                    kept.options = delta.options;
                }
                _ => {
                    self.0.insert(
                        id,
                        Kept {
                            width,
                            height,
                            texels: image.as_raw().to_vec(),
                            options: delta.options,
                        },
                    );
                }
            },
        }
    }

    pub(crate) fn remove(&mut self, id: TextureId) {
        self.0.remove(&id);
    }

    /// Makes with `make`, into `textures`, each texture that has a copy but is not in `textures`; one made keeps its copy
    /// if `keep`, as for a device that may be lost. A texture `make` refuses for good, as `lasting` says of its error, as
    /// an image larger than the GPU takes, loses its copy, and the editor draws without it rather than failing each frame
    /// for it. Any other refusal, as for memory short for now, ends the making with its error, the copy kept, for the next
    /// frame to make it again.
    ///
    /// # Errors
    ///
    /// The error of the first texture `make` refused not for good.
    pub(crate) fn restore<T, E: Display>(
        &mut self,
        textures: &mut HashMap<TextureId, T>,
        mut make: impl FnMut(&Kept) -> Result<T, E>,
        lasting: impl Fn(&E) -> bool,
        keep: bool,
    ) -> Result<(), E> {
        let missing: Vec<TextureId> = self
            .0
            .keys()
            .filter(|id| !textures.contains_key(id))
            .copied()
            .collect();
        for id in missing {
            let Some(kept) = self.0.get(&id) else {
                continue;
            };
            match make(kept) {
                Ok(texture) => {
                    textures.insert(id, texture);
                    if !keep {
                        self.0.remove(&id);
                    }
                }
                Err(refused) if lasting(&refused) => {
                    log::warn!("{} ({id:?}): {refused}", errors::TEXTURE_REFUSED);
                    self.0.remove(&id);
                }
                Err(refused) => return Err(refused),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::Arc;

    use egui::{Color32, ColorImage, ImageData};

    use super::*;

    /// A copy of `width` × `height` texels, each texel's bytes its first byte.
    fn texels(kept: &Kept) -> Vec<u8> {
        kept.texels
            .chunks(BYTES_PER_TEXEL)
            .map(|texel| texel[0])
            .collect()
    }

    /// egui's delta of a `width` × `height` image of `value`, whole or a patch at `at`.
    fn delta(at: Option<[usize; 2]>, width: usize, height: usize, value: u8) -> ImageDelta {
        let image = ColorImage::new(
            [width, height],
            vec![Color32::from_rgba_premultiplied(value, 0, 0, 0); width * height],
        );
        let image = ImageData::Color(Arc::new(image));
        match at {
            Some(at) => ImageDelta::partial(at, image, TextureOptions::default()),
            None => ImageDelta::full(image, TextureOptions::default()),
        }
    }

    /// A GPU that refuses to make textures while `refusing` says, with the error it says.
    struct Gpu {
        refusing: Cell<Option<&'static str>>,
    }

    impl Gpu {
        fn make(&self, kept: &Kept) -> Result<Vec<u8>, &'static str> {
            self.refusing.get().map_or_else(|| Ok(texels(kept)), Err)
        }
    }

    const FOR_NOW: &str = "short of memory";
    const FOR_GOOD: &str = "too large";

    fn lasting(error: &&str) -> bool {
        *error == FOR_GOOD
    }

    #[test]
    fn a_kept_copy_takes_each_patch_as_far_as_it_reaches() {
        let mut kept = Kept {
            width: 3,
            height: 2,
            texels: vec![0; 3 * 2 * BYTES_PER_TEXEL],
            options: TextureOptions::default(),
        };
        // A 2 × 2 patch from the second column lies all within.
        kept.patch([1, 0], 2, 2, &[1; 2 * 2 * BYTES_PER_TEXEL]);
        // A patch past the right edge reaches only as far as the copy.
        kept.patch([2, 1], 2, 1, &[2; 2 * BYTES_PER_TEXEL]);
        assert_eq!(texels(&kept), [0, 1, 1, 0, 1, 2]);
    }

    #[test]
    fn a_whole_image_is_the_copy_and_a_patch_goes_onto_the_copy_there_is() {
        let mut copies = Copies::default();
        let id = TextureId::Managed(0);
        copies.note(id, &delta(Some([0, 0]), 1, 1, 9));
        assert!(
            !copies.0.contains_key(&id),
            "a patch makes no copy of its own"
        );
        copies.note(id, &delta(None, 2, 1, 1));
        copies.note(id, &delta(Some([1, 0]), 1, 1, 2));
        let mut made = HashMap::new();
        let gpu = Gpu {
            refusing: Cell::new(None),
        };
        assert_eq!(
            copies.restore(&mut made, |kept| gpu.make(kept), lasting, true),
            Ok(())
        );
        assert_eq!(made[&id], [1, 2]);
        copies.note(id, &delta(None, 1, 1, 3));
        made.clear();
        assert_eq!(
            copies.restore(&mut made, |kept| gpu.make(kept), lasting, true),
            Ok(())
        );
        assert_eq!(made[&id], [3], "a whole image again replaces the copy");
        copies.note(id, &delta(None, 1, 1, 4));
        made.clear();
        assert_eq!(
            copies.restore(&mut made, |kept| gpu.make(kept), lasting, true),
            Ok(())
        );
        assert_eq!(made[&id], [4], "at its size too");
    }

    #[test]
    fn a_texture_refused_for_now_keeps_its_copy_and_its_patches_and_is_made_later() {
        let mut copies = Copies::default();
        let id = TextureId::Managed(0);
        copies.note(id, &delta(None, 2, 1, 1));
        let gpu = Gpu {
            refusing: Cell::new(Some(FOR_NOW)),
        };
        let mut made = HashMap::new();
        assert_eq!(
            copies.restore(&mut made, |kept| gpu.make(kept), lasting, true),
            Err(FOR_NOW),
            "the frame fails"
        );
        assert!(made.is_empty());
        // A patch meanwhile reaches the copy.
        copies.note(id, &delta(Some([1, 0]), 1, 1, 2));
        gpu.refusing.set(None);
        assert_eq!(
            copies.restore(&mut made, |kept| gpu.make(kept), lasting, true),
            Ok(())
        );
        assert_eq!(made[&id], [1, 2]);
    }

    #[test]
    fn a_texture_made_from_a_copy_not_kept_loses_the_copy_and_takes_patches_itself() {
        let mut copies = Copies::default();
        let id = TextureId::Managed(0);
        // Its setting failed: the whole image is kept, and the patches that come before it is made go onto it.
        copies.note(id, &delta(None, 2, 1, 1));
        copies.note(id, &delta(Some([0, 0]), 1, 1, 2));
        let gpu = Gpu {
            refusing: Cell::new(Some(FOR_NOW)),
        };
        let mut made = HashMap::new();
        let restore = |copies: &mut Copies, made: &mut HashMap<_, _>| {
            copies.restore(made, |kept| gpu.make(kept), lasting, false)
        };
        assert_eq!(restore(&mut copies, &mut made), Err(FOR_NOW));
        copies.note(id, &delta(Some([1, 0]), 1, 1, 3));
        gpu.refusing.set(None);
        assert_eq!(restore(&mut copies, &mut made), Ok(()));
        assert_eq!(made[&id], [2, 3], "the whole image with every patch since");
        assert!(!copies.0.contains_key(&id));
        // A patch after it is made finds no copy, and is the texture's.
        copies.note(id, &delta(Some([0, 0]), 1, 1, 4));
        assert!(!copies.0.contains_key(&id));
    }

    #[test]
    fn a_texture_refused_for_good_loses_its_copy_and_the_others_are_made() {
        let mut copies = Copies::default();
        let (refused, other) = (TextureId::Managed(0), TextureId::Managed(1));
        copies.note(refused, &delta(None, 1, 1, 1));
        copies.note(other, &delta(None, 1, 1, 2));
        let gpu = Gpu {
            refusing: Cell::new(None),
        };
        let mut made = HashMap::new();
        let make = |kept: &Kept| {
            if kept.texels[0] == 1 {
                Err(FOR_GOOD)
            } else {
                gpu.make(kept)
            }
        };
        assert_eq!(copies.restore(&mut made, make, lasting, true), Ok(()));
        assert!(!copies.0.contains_key(&refused));
        assert_eq!(made.get(&other), Some(&vec![2]));
        assert!(!made.contains_key(&refused), "drawn without");
    }
}
