//! Desktop icon artwork, imported icons, and pictures drawn from SVG.

use std::{
    io::{Cursor, Read, Write},
    path::Path,
};

use image::{ImageFormat, ImageReader, RgbaImage, imageops};
use yapfast_core::theme::{self, Theme};
use yapfast_iced::{IconChoice, IconTarget};

pub use crate::APP_ID;

/// A picture as straight (not premultiplied) RGBA, four bytes a pixel.
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

const ICON_SIZE: u32 = 256;
const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_SIDE: u32 = 4096;

fn filename(target: IconTarget) -> &'static str {
    match target {
        IconTarget::Application => "application-icon.png",
        IconTarget::Tray => "tray-icon.png",
    }
}

/// Reads a supported image and fits it on a square canvas.
pub fn prepare(path: &Path) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_FILE + 1).read_to_end(&mut bytes))
        .map_err(|_| "Could not read the chosen image.")?;
    if bytes.len() as u64 > MAX_FILE {
        return Err("Choose an image no larger than 8 MiB.".into());
    }
    let invalid = "Choose a readable PNG, ICO, JPEG or WebP image.";
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| invalid)?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Png | ImageFormat::Ico | ImageFormat::Jpeg | ImageFormat::WebP)
    ) {
        return Err(invalid.into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader.decode().map_err(|err| match err {
        image::ImageError::Limits(_) => "Choose an image up to 4096 × 4096 pixels.",
        _ => invalid,
    })?;
    let mut resized = if (decoded.width(), decoded.height()) == (ICON_SIZE, ICON_SIZE) {
        decoded.into_rgba8()
    } else {
        decoded
            .resize(ICON_SIZE, ICON_SIZE, imageops::FilterType::Lanczos3)
            .into_rgba8()
    };
    if resized.dimensions() != (ICON_SIZE, ICON_SIZE) {
        let mut square = RgbaImage::new(ICON_SIZE, ICON_SIZE);
        imageops::replace(
            &mut square,
            &resized,
            i64::from((ICON_SIZE - resized.width()) / 2),
            i64::from((ICON_SIZE - resized.height()) / 2),
        );
        resized = square;
    }
    let mut png = Cursor::new(Vec::new());
    resized
        .write_to(&mut png, ImageFormat::Png)
        .map_err(|_| "Could not prepare the icon.")?;
    Ok(png.into_inner())
}

/// Replaces the saved copy only once the new file is complete.
pub fn save(root: &Path, target: IconTarget, png: &[u8]) -> Result<(), String> {
    let save = "Could not save the icon in Yapfast’s data folder.";
    std::fs::create_dir_all(root).map_err(|_| save)?;
    let mut file = tempfile::NamedTempFile::new_in(root).map_err(|_| save)?;
    file.write_all(png).map_err(|_| save)?;
    file.persist(root.join(filename(target)))
        .map_err(|_| save)?;
    Ok(())
}

pub enum Artwork {
    Default,
    Theme(&'static Theme),
    Custom(RgbaImage),
}

impl Artwork {
    pub fn load(root: &Path, target: IconTarget, choice: &IconChoice) -> Self {
        match choice {
            IconChoice::Default => Self::Default,
            IconChoice::Theme(id) => {
                theme::find(id).map_or(Self::Default, |preset| Self::Theme(&preset.theme))
            }
            IconChoice::Custom => {
                let path = root.join(filename(target));
                let result = ImageReader::open(path).ok().and_then(|mut reader| {
                    let mut limits = image::Limits::default();
                    limits.max_image_width = Some(ICON_SIZE);
                    limits.max_image_height = Some(ICON_SIZE);
                    reader.limits(limits);
                    reader.decode().ok()
                });
                result.map_or(Self::Default, |image| Self::Custom(image.into_rgba8()))
            }
        }
    }

    #[cfg(any(target_os = "linux", windows))]
    pub fn window(&self, size: u32) -> Option<Rgba> {
        let svg = include_str!("../assets/icons/app/icon.svg");
        match self {
            Self::Default => rasterize(svg.as_bytes(), size),
            Self::Theme(theme) => {
                let svg = svg
                    .replace("#ffbf47", &format!("#{:06x}", theme.accent.rgb_part()))
                    .replace("#1d1607", &format!("#{:06x}", theme.on_accent.rgb_part()));
                rasterize(svg.as_bytes(), size)
            }
            Self::Custom(image) => Some(rgba(scale(image, size))),
        }
    }

    #[cfg(any(target_os = "linux", windows))]
    pub fn tray_voice(
        &self,
        size: u32,
        unread: bool,
        voice: yapfast_iced::TrayVoice,
    ) -> Option<Rgba> {
        use yapfast_iced::TrayVoice;
        let svg = match voice {
            TrayVoice::Disconnected => return self.tray(size, unread),
            TrayVoice::Idle => {
                return rasterize(
                    br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24">
                        <circle cx="12" cy="12" r="9.5" fill="#43b581" fill-opacity="0.15" stroke="#43b581" stroke-opacity="0.8" stroke-width="1.5"/>
                    </svg>"##,
                    size,
                );
            }
            TrayVoice::Speaking => {
                return rasterize(
                    br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24">
                        <circle cx="12" cy="12" r="10.25" fill="#43b581"/>
                    </svg>"##,
                    size,
                );
            }
            TrayVoice::Muted => include_str!("../assets/icons/ui/mic-off.svg"),
            TrayVoice::Deafened => include_str!("../assets/icons/ui/headphone-off.svg"),
        };
        // The existing symbols cut a transparent gap around the diagonal.
        // Color the slash red and the symbol white for the system tray.
        let svg = svg
            .replace(
                r#"stroke="currentColor" stroke-linecap="round" stroke-width="2""#,
                r##"stroke="#f0545e" stroke-linecap="round" stroke-width="2""##,
            )
            .replace("currentColor", "#fff");
        rasterize(svg.as_bytes(), size)
    }

    pub fn tray(&self, size: u32, unread: bool) -> Option<Rgba> {
        let accent = match self {
            Self::Default => 0xffbf47,
            Self::Theme(theme) => theme.accent.rgb_part(),
            Self::Custom(image) => {
                let mut pixels = scale(image, size);
                if unread {
                    let badge = rasterize(
                        br##"<svg xmlns="http://www.w3.org/2000/svg" width="78" height="78">
                            <circle cx="61" cy="61" r="16" fill="#202126"/>
                            <circle cx="61" cy="61" r="12" fill="#f0545e"/>
                        </svg>"##,
                        size,
                    )?;
                    let badge = RgbaImage::from_raw(badge.width, badge.height, badge.pixels)?;
                    imageops::overlay(&mut pixels, &badge, 0, 0);
                }
                return Some(rgba(pixels));
            }
        };
        let mut svg = include_str!("../assets/icons/ui/logo.svg").replacen(
            r##"fill="#fff" mask"##,
            &format!("fill=\"#{accent:06x}\" mask"),
            1,
        );
        if unread {
            svg = svg
                .replacen("</mask>", r#"<circle cx="74" cy="74" r="21" /></mask>"#, 1)
                .replacen(
                    "</svg>",
                    r##"<circle cx="74" cy="74" r="15" fill="#f0545e" /></svg>"##,
                    1,
                );
        }
        rasterize(svg.as_bytes(), size)
    }
}

fn scale(image: &RgbaImage, size: u32) -> RgbaImage {
    imageops::resize(image, size, size, imageops::FilterType::Lanczos3)
}

fn rgba(image: RgbaImage) -> Rgba {
    let (width, height) = image.dimensions();
    Rgba {
        width,
        height,
        pixels: image.into_raw(),
    }
}

/// An SVG drawn `size` pixels across its wider side, with resvg.
pub fn rasterize(svg: &[u8], size: u32) -> Option<Rgba> {
    use resvg::{tiny_skia, usvg};
    let tree =
        usvg::Tree::from_data(svg, &usvg::Options::default(), &usvg::Resolvers::default()).ok()?;
    let view = tree.size();
    let scale = size as f32 / view.width().max(view.height()).max(1.0);
    let width = (view.width() * scale).round().max(1.0) as u32;
    let height = (view.height() * scale).round().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let pixels = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let pixel = pixel.demultiply();
            [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()]
        })
        .collect();
    Some(Rgba {
        width,
        height,
        pixels,
    })
}

/// The icon in packaging/windows/yapfast.rc.
#[cfg(windows)]
const RESOURCE: u16 = 1;

#[cfg(windows)]
pub(crate) struct NativeIcon(pub windows_sys::Win32::UI::WindowsAndMessaging::HICON);

#[cfg(windows)]
impl NativeIcon {
    pub fn from_rgba(mut image: Rgba) -> Option<Self> {
        use windows_sys::Win32::{
            System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::CreateIcon,
        };
        for pixel in image.pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        // Rows of the 1-bit mask are padded to 16 bits.
        let mask = vec![0u8; image.width.div_ceil(16) as usize * 2 * image.height as usize];
        // SAFETY: both buffers hold the requested number of rows and live across the call.
        let handle = unsafe {
            CreateIcon(
                GetModuleHandleW(std::ptr::null()),
                image.width as i32,
                image.height as i32,
                1,
                32,
                mask.as_ptr(),
                image.pixels.as_ptr(),
            )
        };
        (!handle.is_null()).then(|| Self(handle))
    }

    fn from_resource(size: i32) -> Option<Self> {
        use windows_sys::Win32::{
            System::LibraryLoader::GetModuleHandleW,
            UI::WindowsAndMessaging::{IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW},
        };
        // SAFETY: RESOURCE identifies the icon in this executable's resource table.
        let handle = unsafe {
            LoadImageW(
                GetModuleHandleW(std::ptr::null()),
                RESOURCE as usize as *const u16,
                IMAGE_ICON,
                size,
                size,
                LR_DEFAULTCOLOR,
            )
        };
        (!handle.is_null()).then(|| Self(handle))
    }
}

#[cfg(windows)]
impl Drop for NativeIcon {
    fn drop(&mut self) {
        // SAFETY: this icon is owned here and no longer in use.
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon(self.0) };
    }
}

#[cfg(windows)]
struct WindowIcons {
    normal: [NativeIcon; 2],
    unread: [NativeIcon; 2],
    marked: std::cell::Cell<bool>,
}

#[cfg(windows)]
fn with_dot(artwork: &Artwork, size: u32) -> Option<Rgba> {
    let base = artwork.window(size)?;
    let mut image = RgbaImage::from_raw(base.width, base.height, base.pixels)?;
    let dot = rasterize(
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64">
            <circle cx="13" cy="13" r="13" fill="#202126"/>
            <circle cx="13" cy="13" r="10.5" fill="#ff3447"/>
        </svg>"##,
        size,
    )?;
    let dot = RgbaImage::from_raw(dot.width, dot.height, dot.pixels)?;
    imageops::overlay(&mut image, &dot, 0, 0);
    Some(rgba(image))
}

#[cfg(windows)]
const ICON_PROPERTY: windows_sys::core::PCWSTR = windows_sys::w!("YapfastWindowIcons");

#[cfg(windows)]
fn taskbar_created() -> u32 {
    static MESSAGE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MESSAGE.get_or_init(|| {
        // SAFETY: the string is static and nul-terminated.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(windows_sys::w!(
                "TaskbarButtonCreated"
            ))
        }
    })
}

#[cfg(windows)]
fn overlay_dot() -> Option<NativeIcon> {
    let dot = rasterize(
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32">
          <circle cx="16" cy="16" r="15" fill="#202126"/>
          <circle cx="16" cy="16" r="12" fill="#ff3447"/>
        </svg>"##,
        32,
    )?;
    NativeIcon::from_rgba(dot)
}

// A pinned taskbar button can keep the shortcut's icon despite WM_SETICON.
#[cfg(windows)]
fn overlay(
    window: windows_sys::Win32::Foundation::HWND,
    unread: bool,
) -> windows::core::Result<()> {
    use windows::Win32::{
        Foundation::{HWND, RPC_E_CHANGED_MODE},
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::{
            Shell::{ITaskbarList3, TaskbarList},
            WindowsAndMessaging::HICON,
        },
    };
    let dot = if unread {
        Some(overlay_dot().ok_or_else(windows::core::Error::from_thread)?)
    } else {
        None
    };
    let icon = dot.as_ref().map_or(HICON::default(), |i| HICON(i.0));
    // SAFETY: initialize COM on this window's thread. An existing apartment
    // of another type is usable, but does not give us a reference to release.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if init != RPC_E_CHANGED_MODE {
            init.ok()?;
        }
        let result = (|| {
            let bar: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)?;
            bar.HrInit()?;
            bar.SetOverlayIcon(HWND(window), icon, windows::core::w!("Yapfast"))
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        result
    }
}

#[cfg(windows)]
fn show_overlay(window: windows_sys::Win32::Foundation::HWND, unread: bool) {
    if let Err(error) = overlay(window, unread) {
        tracing::warn!(%error, "could not set Yapfast's taskbar notification");
    }
}

/// Gives the running window its own icons at the Windows title bar and
/// taskbar sizes. The window owns both pairs until they are replaced or it closes.
#[cfg(windows)]
pub fn set_on(window: windows_sys::Win32::Foundation::HWND, artwork: &Artwork, unread: bool) {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                GetPropW, GetSystemMetrics, RemovePropW, SM_CXICON, SM_CXSMICON, SetPropW,
                WM_NCDESTROY,
            },
        },
    };

    const SUBCLASS_ID: usize = 0;

    unsafe extern "system" fn dispose(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        id: usize,
        _: usize,
    ) -> LRESULT {
        // SAFETY: the subclass runs on the window's thread. On destruction
        // its property owns the box installed by set_on.
        unsafe {
            if message != 0 && message == taskbar_created() {
                let marked = GetPropW(window, ICON_PROPERTY)
                    .cast::<WindowIcons>()
                    .as_ref()
                    .is_some_and(|icons| icons.marked.get());
                if marked {
                    show_overlay(window, true);
                }
            }
            if message == WM_NCDESTROY {
                RemoveWindowSubclass(window, Some(dispose), id);
                let icons = RemovePropW(window, ICON_PROPERTY).cast::<WindowIcons>();
                let result = DefSubclassProc(window, message, wparam, lparam);
                if !icons.is_null() {
                    drop(Box::from_raw(icons));
                }
                return result;
            }
            DefSubclassProc(window, message, wparam, lparam)
        }
    }

    let load = |metric, marked: bool| {
        // SAFETY: the metric has no pointer arguments and is a system icon size.
        let size = unsafe { GetSystemMetrics(metric) }.clamp(16, ICON_SIZE as i32);
        if marked {
            return NativeIcon::from_rgba(with_dot(artwork, size as u32)?);
        }
        if matches!(artwork, Artwork::Default)
            && let Some(icon) = NativeIcon::from_resource(size)
        {
            return Some(icon);
        }
        NativeIcon::from_rgba(artwork.window(size as u32)?)
    };
    let pair = |marked| Some([load(SM_CXSMICON, marked)?, load(SM_CXICON, marked)?]);
    let (Some(normal), Some(marked)) = (pair(false), pair(true)) else {
        return;
    };
    let icons = Box::into_raw(Box::new(WindowIcons {
        normal,
        unread: marked,
        marked: std::cell::Cell::new(false),
    }));
    // SAFETY: the caller owns the live window on this thread. The subclass
    // releases its icon property on destruction. Only the previous box can
    // be released after replacing the icons.
    unsafe {
        let previous = GetPropW(window, ICON_PROPERTY).cast::<WindowIcons>();
        if SetWindowSubclass(window, Some(dispose), SUBCLASS_ID, 0) == 0
            || SetPropW(window, ICON_PROPERTY, icons.cast()) == 0
        {
            drop(Box::from_raw(icons));
            return;
        }
        if let Some(old) = previous.as_ref() {
            (*icons).marked.set(old.marked.get());
        }
        set_taskbar(window, unread);
        if !previous.is_null() {
            drop(Box::from_raw(previous));
        }
    }
}

#[cfg(windows)]
pub fn set_taskbar(window: windows_sys::Win32::Foundation::HWND, unread: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetPropW, ICON_BIG, ICON_SMALL, SendMessageW, WM_SETICON,
    };
    // SAFETY: the window owns both pairs until replacement or WM_NCDESTROY.
    let Some(icons) = (unsafe {
        GetPropW(window, ICON_PROPERTY)
            .cast::<WindowIcons>()
            .as_ref()
    }) else {
        return;
    };
    let changed = icons.marked.replace(unread) != unread;
    let pair = if unread { &icons.unread } else { &icons.normal };
    let [small, big] = pair.each_ref().map(|icon| icon.0 as isize);
    // Explorer may use the small icon for compact taskbar buttons.
    // SAFETY: both handles belong to this live window on its owning thread.
    unsafe {
        SendMessageW(window, WM_SETICON, ICON_SMALL as usize, small);
        SendMessageW(window, WM_SETICON, ICON_BIG as usize, big);
    }
    if changed {
        show_overlay(window, unread);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn taskbar_dot_switches_both_native_sizes_and_restores_the_originals() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, ICON_BIG, ICON_SMALL, SendMessageW, WM_GETICON,
        };
        // SAFETY: this test owns a hidden static window on the current thread.
        unsafe {
            let window = CreateWindowExW(
                0,
                windows_sys::w!("STATIC"),
                std::ptr::null(),
                0,
                0,
                0,
                64,
                64,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            assert!(!window.is_null());
            let handles = || {
                [ICON_SMALL, ICON_BIG]
                    .map(|size| SendMessageW(window, WM_GETICON, size as usize, 0))
            };
            set_on(window, &Artwork::Default, false);
            let normal = handles();
            set_taskbar(window, true);
            let marked = handles();
            let applied = overlay(window, true);
            let created = taskbar_created();
            SendMessageW(window, created, 0, 0);
            set_taskbar(window, false);
            let cleared = overlay(window, false);
            let restored = handles();
            assert_ne!(DestroyWindow(window), 0);
            assert_ne!(created, 0);
            applied.expect("Windows should accept the taskbar overlay");
            cleared.expect("Windows should clear the taskbar overlay");
            assert!(!normal.contains(&0) && !marked.contains(&0));
            assert_ne!(normal[0], marked[0]);
            assert_ne!(normal[1], marked[1]);
            assert_eq!(normal, restored);
        }
    }

    #[cfg(windows)]
    #[test]
    fn taskbar_dot_preserves_artwork_outside_the_upper_left_corner() {
        let custom = Artwork::Custom(RgbaImage::from_pixel(
            64,
            64,
            image::Rgba([1, 200, 80, 255]),
        ));
        for artwork in [Artwork::Default, custom] {
            for size in [16, 20, 24, 32, 48, 64] {
                let plain = artwork.window(size).unwrap();
                let marked = with_dot(&artwork, size).unwrap();
                let center = size / 5;
                let at = ((center * size + center) * 4) as usize;
                assert_eq!(&marked.pixels[at..at + 4], &[255, 52, 71, 255]);
                for (i, pixel) in marked.pixels.chunks_exact(4).enumerate() {
                    let n = size as usize;
                    if i % n >= n / 2 || i / n >= n / 2 {
                        assert_eq!(pixel, &plain.pixels[i * 4..i * 4 + 4]);
                    }
                }
                assert!(NativeIcon::from_rgba(marked).is_some());
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_window_icon_is_drawn_square() {
        let icon = Artwork::Default.window(64).unwrap();
        assert_eq!((icon.width, icon.height), (64, 64));
        assert!(
            icon.pixels
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[3] == 255)
        );
    }

    #[test]
    fn a_custom_icon_is_kept_independently_and_the_tray_badges_it() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let source = root.join("source.png");
        let green = image::Rgba([40, 180, 60, 255]);
        RgbaImage::from_pixel(64, 32, green).save(&source).unwrap();
        let prepared = prepare(&source).unwrap();
        save(root, IconTarget::Tray, &prepared).unwrap();
        std::fs::remove_file(source).unwrap();

        let artwork = Artwork::load(root, IconTarget::Tray, &IconChoice::Custom);
        let Artwork::Custom(image) = &artwork else {
            panic!("the saved tray icon should survive removal of its source");
        };
        assert_eq!(image.dimensions(), (ICON_SIZE, ICON_SIZE));
        assert_eq!(image.get_pixel(128, 128), &green);
        assert_eq!(image.get_pixel(128, 0)[3], 0);
        assert!(matches!(
            Artwork::load(root, IconTarget::Application, &IconChoice::Custom),
            Artwork::Default
        ));

        let red = |pixel: &[u8]| pixel == [0xf0, 0x54, 0x5e, 255];
        assert!(
            !artwork
                .tray(32, false)
                .unwrap()
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| red(pixel))
        );
        assert!(
            artwork
                .tray(32, true)
                .unwrap()
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| red(pixel))
        );
    }
}
