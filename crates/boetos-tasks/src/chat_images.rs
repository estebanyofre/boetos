//! Las imágenes que la persona adjunta a un mensaje
//! ([ADR-0028](../../../Docs/adr/0028-imagenes-en-el-chat.md)).
//!
//! Viven como archivos en una carpeta por chat; el mensaje las nombra en un bloque que escribe
//! el anfitrión. Solo se admiten PNG y JPEG, y se guardan sin metadatos (EXIF, ubicación,
//! comentarios ni datos pegados al final).

use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use serde::{Deserialize, Serialize};

/// Apertura del bloque de un mensaje que nombra sus imágenes.
pub const IMAGES_FENCE: &str = "```boetos-images";
pub const MAX_IMAGES: usize = 4;
/// Por imagen, ya decodificada. Entra en el tope de 5 MB en base64 de los proveedores.
pub const MAX_IMAGE_BYTES: usize = 3_750_000;
const MAX_SIDE: u32 = 8_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageRef {
    pub id: String,
    pub mime: String,
}

#[derive(Serialize, Deserialize)]
struct Block {
    images: Vec<ImageRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageError {
    /// No es un PNG ni un JPEG legible.
    Invalid,
    TooLarge,
    TooMany,
    Storage,
}

impl From<io::Error> for ImageError {
    fn from(_: io::Error) -> Self {
        Self::Storage
    }
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Solo los bloques que hacen falta para dibujar la imagen.
fn clean_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = PNG.to_vec();
    let mut at = PNG.len();
    let mut sized = false;
    let mut drawn = false;
    loop {
        let length = u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize;
        let end = at.checked_add(12)?.checked_add(length)?;
        let chunk = bytes.get(at..end)?;
        match &chunk[4..8] {
            b"IHDR" => {
                let side = |from: usize| {
                    Some(u32::from_be_bytes(
                        chunk.get(from..from + 4)?.try_into().ok()?,
                    ))
                };
                let (width, height) = (side(8)?, side(12)?);
                if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
                    return None;
                }
                sized = true;
                out.extend_from_slice(chunk);
            }
            b"IDAT" => {
                drawn = true;
                out.extend_from_slice(chunk);
            }
            b"IEND" => {
                out.extend_from_slice(chunk);
                return (sized && drawn).then_some(out);
            }
            b"PLTE" | b"tRNS" | b"gAMA" | b"cHRM" | b"sRGB" | b"iCCP" => {
                out.extend_from_slice(chunk);
            }
            _ => {}
        }
        at = end;
    }
}

/// Recorre los segmentos hasta el fin de imagen y deja fuera los de metadatos.
fn clean_jpeg(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0xFF, 0xD8];
    let mut at = 2;
    let mut sized = false;
    let mut scanned = false;
    loop {
        if *bytes.get(at)? != 0xFF {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        match marker {
            0xFF => {
                at += 1;
                continue;
            }
            0xD9 => {
                out.extend_from_slice(&[0xFF, 0xD9]);
                return (sized && scanned).then_some(out);
            }
            0x01 | 0xD0..=0xD8 => return None,
            _ => {}
        }
        let length = usize::from(u16::from_be_bytes(
            bytes.get(at + 2..at + 4)?.try_into().ok()?,
        ));
        let mut end = at + 2 + length;
        let segment = bytes.get(at..end).filter(|_| length >= 2)?;
        let keep = match marker {
            // Perfil de color; otros APP2 traen más fotos con sus metadatos.
            0xE2 => segment
                .get(4..)
                .is_some_and(|data| data.starts_with(b"ICC_PROFILE")),
            0xE0 | 0xEE => true,
            0xE1..=0xEF | 0xFE => false,
            0xC0..=0xCF if !matches!(marker, 0xC4 | 0xC8 | 0xCC) => {
                let side = |from: usize| {
                    Some(u32::from(u16::from_be_bytes(
                        segment.get(from..from + 2)?.try_into().ok()?,
                    )))
                };
                let (height, width) = (side(5)?, side(7)?);
                if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
                    return None;
                }
                sized = true;
                true
            }
            _ => true,
        };
        if keep {
            out.extend_from_slice(segment);
        }
        if marker == 0xDA {
            // Datos comprimidos: siguen hasta el próximo marcador que no sea de relleno.
            let from = end;
            loop {
                let pair = bytes.get(end..end + 2)?;
                if pair[0] == 0xFF && !matches!(pair[1], 0x00 | 0xD0..=0xD7 | 0xFF) {
                    break;
                }
                end += 1;
            }
            out.extend_from_slice(&bytes[from..end]);
            scanned = true;
        }
        at = end;
    }
}

/// La imagen sin metadatos y su tipo.
pub fn clean_image(bytes: &[u8]) -> Result<(&'static str, Vec<u8>), ImageError> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(ImageError::TooLarge);
    }
    let cleaned = if bytes.starts_with(PNG) {
        clean_png(bytes).map(|out| ("image/png", out))
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        clean_jpeg(bytes).map(|out| ("image/jpeg", out))
    } else {
        None
    };
    cleaned.ok_or(ImageError::Invalid)
}

/// El texto de un mensaje sin su bloque de imágenes, y las que nombra. Solo cuenta un bloque
/// que cierra el mensaje, como lo escribe el anfitrión.
pub fn split_images(content: &str) -> (&str, Vec<ImageRef>) {
    let none = (content, Vec::new());
    let Some(at) = content.rfind(IMAGES_FENCE) else {
        return none;
    };
    let Some(json) = content[at + IMAGES_FENCE.len()..]
        .strip_prefix('\n')
        .and_then(|rest| rest.trim_end().strip_suffix("\n```"))
    else {
        return none;
    };
    match serde_json::from_str::<Block>(json) {
        Ok(block) => (content[..at].trim_end(), block.images),
        Err(_) => none,
    }
}

/// `text` seguido del bloque que nombra `images`.
pub fn with_images(text: &str, images: Vec<ImageRef>) -> String {
    let json = serde_json::to_string(&Block { images }).unwrap_or_default();
    let block = format!("{IMAGES_FENCE}\n{json}\n```");
    match text.trim_end() {
        "" => block,
        text => format!("{text}\n\n{block}"),
    }
}

fn plain(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn extension(mime: &str) -> Option<&'static str> {
    match mime {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        _ => None,
    }
}

#[derive(Debug)]
pub struct ChatImages(PathBuf);

impl ChatImages {
    pub fn new(dir: PathBuf) -> Self {
        Self(dir)
    }

    fn path(&self, conversation: &str, image: &ImageRef) -> Option<PathBuf> {
        (plain(conversation) && plain(&image.id)).then_some(())?;
        let name = format!("{}.{}", image.id, extension(&image.mime)?);
        Some(self.0.join(conversation).join(name))
    }

    /// Guarda las imágenes de un mensaje: todas o ninguna.
    pub fn save(
        &self,
        conversation: &str,
        images: &[Vec<u8>],
    ) -> Result<Vec<ImageRef>, ImageError> {
        if images.len() > MAX_IMAGES {
            return Err(ImageError::TooMany);
        }
        if !plain(conversation) {
            return Err(ImageError::Invalid);
        }
        let cleaned = images
            .iter()
            .map(|bytes| clean_image(bytes))
            .collect::<Result<Vec<_>, _>>()?;
        fs::create_dir_all(self.0.join(conversation))?;
        let mut saved = Vec::new();
        for (mime, bytes) in cleaned {
            let image = ImageRef {
                id: uuid::Uuid::new_v4().simple().to_string(),
                mime: mime.to_owned(),
            };
            let written = self
                .path(conversation, &image)
                .ok_or(ImageError::Invalid)
                .and_then(|path| Ok(fs::write(path, bytes)?));
            if let Err(error) = written {
                self.discard(conversation, &saved);
                return Err(error);
            }
            saved.push(image);
        }
        Ok(saved)
    }

    /// Los bytes de una imagen de ese chat; `None` si ya no está.
    pub fn load(&self, conversation: &str, image: &ImageRef) -> Option<Vec<u8>> {
        fs::read(self.path(conversation, image)?).ok()
    }

    /// Borra imágenes recién guardadas cuyo mensaje no se pudo crear.
    pub fn discard(&self, conversation: &str, images: &[ImageRef]) {
        for image in images {
            if let Some(path) = self.path(conversation, image) {
                let _ = fs::remove_file(path);
            }
        }
    }

    /// Borra las de un chat eliminado.
    pub fn forget(&self, conversation: &str) {
        if plain(conversation) {
            let _ = fs::remove_dir_all(self.0.join(conversation));
        }
    }

    /// Borra las de chats que ya no existen y, con retención, las más viejas que `max_age`.
    pub fn sweep(&self, conversations: &HashSet<String>, max_age: Option<Duration>) {
        let entries = |dir: &Path| {
            fs::read_dir(dir)
                .map(|all| all.flatten().collect::<Vec<_>>())
                .unwrap_or_default()
        };
        for folder in entries(&self.0) {
            let name = folder.file_name().to_string_lossy().into_owned();
            if !conversations.contains(&name) {
                let _ = fs::remove_dir_all(folder.path());
                continue;
            }
            let Some(max_age) = max_age else { continue };
            for file in entries(&folder.path()) {
                let old = file
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .is_ok_and(|at| {
                        SystemTime::now()
                            .duration_since(at)
                            .is_ok_and(|age| age > max_age)
                    });
                if old {
                    let _ = fs::remove_file(file.path());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(kind: &[u8], data: &[u8]) -> Vec<u8> {
        let mut out = (data.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&[0; 4]);
        out
    }

    fn png(extra: &[u8]) -> Vec<u8> {
        let mut out = PNG.to_vec();
        out.extend(chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]));
        out.extend_from_slice(extra);
        out.extend(chunk(b"IDAT", b"datos"));
        out.extend(chunk(b"IEND", b""));
        out
    }

    fn segment(marker: u8, data: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF, marker];
        out.extend_from_slice(&(data.len() as u16 + 2).to_be_bytes());
        out.extend_from_slice(data);
        out
    }

    fn jpeg(extra: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8];
        out.extend_from_slice(extra);
        out.extend(segment(0xC0, &[8, 0, 1, 0, 1, 1, 1, 0x11, 0]));
        out.extend(segment(0xDA, &[1, 1, 0, 0, 63, 0]));
        out.extend_from_slice(&[0x12, 0xFF, 0x00, 0x34]);
        out.extend_from_slice(&[0xFF, 0xD9]);
        out
    }

    #[test]
    fn metadata_location_and_trailing_data_are_removed() {
        let mut dirty = png(&[chunk(b"eXIf", b"GPS"), chunk(b"tEXt", b"autor")].concat());
        dirty.extend_from_slice(b"pegado al final");
        assert_eq!(clean_image(&dirty).unwrap(), ("image/png", png(b"")));
        let mut dirty = jpeg(
            &[
                segment(0xE1, b"Exif\0\0GPS"),
                segment(0xE2, b"MPF\0foto"),
                segment(0xFE, b"comentario"),
            ]
            .concat(),
        );
        dirty.extend_from_slice(b"video pegado \xFF\xD9");
        assert_eq!(clean_image(&dirty).unwrap(), ("image/jpeg", jpeg(b"")));
    }

    #[test]
    fn only_readable_images_within_the_limits_are_saved() {
        let dir = tempfile::tempdir().unwrap();
        let images = ChatImages::new(dir.path().to_owned());
        for bad in [b"GIF89a".to_vec(), PNG.to_vec(), vec![0xFF, 0xD8, 0xFF]] {
            assert_eq!(images.save("c", &[bad]), Err(ImageError::Invalid));
        }
        let huge = png(&chunk(b"IDAT", &vec![0; MAX_IMAGE_BYTES]));
        assert_eq!(images.save("c", &[huge]), Err(ImageError::TooLarge));
        let many = vec![png(b""); MAX_IMAGES + 1];
        assert_eq!(images.save("c", &many), Err(ImageError::TooMany));
        assert_eq!(images.save("../c", &[png(b"")]), Err(ImageError::Invalid));
        // Si una falla, no queda ninguna.
        assert!(images.save("c", &[png(b""), b"x".to_vec()]).is_err());
        assert!(!dir.path().join("c").exists());
    }

    #[test]
    fn images_are_named_in_the_message_and_go_away_with_the_chat() {
        let dir = tempfile::tempdir().unwrap();
        let images = ChatImages::new(dir.path().to_owned());
        let saved = images.save("c", &[png(b"")]).unwrap();
        let content = with_images("¿Qué es?", saved.clone());
        assert_eq!(split_images(&content), ("¿Qué es?", saved.clone()));
        assert_eq!(split_images(&with_images("", saved.clone())).0, "");
        let quoted = format!("{content}\n\ny algo más");
        assert!(split_images(&quoted).1.is_empty());
        assert!(images.load("c", &saved[0]).is_some());
        assert!(images.load("otro", &saved[0]).is_none());

        let alive = HashSet::from(["c".to_owned()]);
        images.sweep(&alive, None);
        assert!(images.load("c", &saved[0]).is_some());
        images.sweep(&alive, Some(Duration::ZERO));
        assert!(images.load("c", &saved[0]).is_none());
        images.save("c", &[png(b"")]).unwrap();
        images.sweep(&HashSet::new(), None);
        assert!(!dir.path().join("c").exists());
    }

    #[tokio::test]
    async fn a_phone_retry_with_images_returns_the_saved_message() {
        use crate::ConversationRepository as _;
        let dir = tempfile::tempdir().unwrap();
        let db = crate::SqliteRepository::open(dir.path().join("t.sqlite"))
            .await
            .unwrap();
        let chat = db.create_conversation("x").await.unwrap().id;
        let text = |id: &str| {
            let image = ImageRef {
                id: id.into(),
                mime: "image/png".into(),
            };
            with_images("mirá", vec![image])
        };
        let key = || "phone:1".to_owned();
        let (first, inserted) = db
            .append_phone_message(&chat, key(), &text("a"))
            .await
            .unwrap();
        assert!(inserted);
        let (again, inserted) = db
            .append_phone_message(&chat, key(), &text("b"))
            .await
            .unwrap();
        assert!(!inserted && again.content == first.content);
        assert!(db.append_phone_message(&chat, key(), "mirá").await.is_err());
    }
}
