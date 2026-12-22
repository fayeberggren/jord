//! Which images the compositor takes, and which graphics card it draws with.

use crate::{gpu::Result, protocol::Object, wayland::Event};
use std::{
    fs::File,
    os::{fd::OwnedFd, unix::fs::FileExt},
};

/// Format of every image: `DRM_FORMAT_XBGR8888`, the kernel's name for the renderer's format
/// without its transparency, so that the display can show it directly.
pub const FORMAT: u32 = u32::from_le_bytes(*b"XB24");

// Numbers of events.
pub const FORMATS_ON_DONE: u16 = 0;
pub const FORMATS_ON_FORMAT_TABLE: u16 = 1;
const FORMATS_ON_MAIN_DEVICE: u16 = 2;
const FORMATS_ON_TRANCHE_DONE: u16 = 3;
const FORMATS_ON_TRANCHE_FORMATS: u16 = 5;

/// Layouts of images that the compositor takes, by their modifiers: groups that it likes
/// ever less.
pub type Offers = Vec<Vec<u64>>;

/// Collects the parts in which [`Offers`] arrive.
#[derive(Default)]
pub struct Formats {
    /// The device number of the graphics card that the compositor draws with, or zero if
    /// it does not tell.
    pub device: u64,
    /// Formats and their modifiers, which the groups refer to.
    table: Vec<(u32, u64)>,
    group: Vec<u64>,
    groups: Offers,
}
impl Formats {
    /// Takes in an event of the object [`Object::Formats`] and the file that came with it.
    /// Returns the offers once they are complete. O(entries of the table, or of the group).
    pub fn handle(
        &mut self,
        mut event: Event<Object>,
        descriptor: Option<OwnedFd>,
    ) -> Result<Option<Offers>> {
        match event.opcode {
            FORMATS_ON_FORMAT_TABLE => {
                if let Some(descriptor) = descriptor {
                    self.table = format_table(descriptor.into(), event.uint()?)?;
                }
            }
            FORMATS_ON_MAIN_DEVICE => {
                let number = <[u8; 8]>::try_from(event.array()?)
                    .map_err(|_| "The compositor's graphics card has no device number")?;
                self.device = u64::from_ne_bytes(number);
            }
            FORMATS_ON_TRANCHE_FORMATS => {
                for index in event.array()?.as_chunks::<2>().0 {
                    let index = usize::from(u16::from_ne_bytes(*index));
                    let (format, modifier) = *(self.table.get(index))
                        .ok_or("The compositor offers an image format that it does not name")?;
                    if format == FORMAT {
                        self.group.push(modifier);
                    }
                }
            }
            FORMATS_ON_TRANCHE_DONE => self.groups.push(std::mem::take(&mut self.group)),
            FORMATS_ON_DONE => {
                if self.groups.is_empty() {
                    return Err("The compositor takes no images from the graphics card".into());
                }
                return Ok(Some(std::mem::take(&mut self.groups)));
            }
            _ => {}
        }
        Ok(None)
    }
}

/// Reads pairs of a format and a modifier. O(size).
fn format_table(file: File, size: u32) -> Result<Vec<(u32, u64)>> {
    const ENTRY: usize = 16;
    // The groups' 16-bit indices reach no further.
    let mut bytes = vec![0; (size as usize).min(ENTRY << 16)];
    file.read_exact_at(&mut bytes, 0)
        .map_err(|error| format!("Cannot read the compositor's image formats: {error}"))?;
    let entries = bytes.as_chunks::<ENTRY>().0.iter();
    Ok(entries
        .map(|entry| {
            let number = u128::from_le_bytes(*entry);
            (number as u32, (number >> 64) as u64)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        wayland::{Argument::Uint, tests::temporary_file},
        window::tests::Scene,
    };

    /// Sends the format table with pairs of a format and a modifier.
    fn send_table(scene: &mut Scene, entries: &[(u32, u64)]) {
        let content: Vec<u8> = (entries.iter())
            .flat_map(|(format, modifier)| {
                (u128::from(*format) | u128::from(*modifier) << 64).to_le_bytes()
            })
            .collect();
        scene.compositor.attach(temporary_file(&content));
        let formats = scene.id(Object::Formats);
        let size = Uint(content.len() as u32);
        scene
            .send(formats, FORMATS_ON_FORMAT_TABLE, &[size])
            .unwrap();
    }
    /// Sends a group with one entry of the table.
    fn send_group(scene: &mut Scene, index: u32) -> Result<()> {
        let formats = scene.id(Object::Formats);
        scene.send(formats, FORMATS_ON_TRANCHE_FORMATS, &[Uint(2), Uint(index)])?;
        scene.send(formats, FORMATS_ON_TRANCHE_DONE, &[])
    }

    #[test]
    fn offers_refer_to_the_last_table() {
        let mut scene = Scene::new(&[]);
        let formats = scene.id(Object::Formats);
        send_table(&mut scene, &[(FORMAT, 7), (1, 8), (FORMAT, 9)]);
        for index in [2, 1, 0] {
            send_group(&mut scene, index).unwrap();
        }
        assert!(scene.window.offers().is_empty());
        scene.send(formats, FORMATS_ON_DONE, &[]).unwrap();
        assert_eq!(*scene.window.offers(), [vec![9], vec![], vec![7]]);
        // Later offers may come without a table.
        send_group(&mut scene, 0).unwrap();
        scene.send(formats, FORMATS_ON_DONE, &[]).unwrap();
        assert_eq!(*scene.window.offers(), [[7]]);

        let error = send_group(&mut scene, 3).unwrap_err().to_string();
        assert!(error.contains("does not name"), "{error}");
        let short = File::from(temporary_file(&[0; 24]));
        let error = format_table(short, 32).unwrap_err().to_string();
        assert!(error.contains("Cannot read"), "{error}");
    }
}
