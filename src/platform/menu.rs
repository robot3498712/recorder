use super::ui::*;
use super::*;
pub fn popup(hwnd: HWND, s: &Settings) -> Res<usize> {
    unsafe {
        let menu = CreatePopupMenu()?;
        let groups: &[(usize, usize, &[&str])] = &[
            (1, s.custom as _, &["Entire Screen", "Custom Area..."]),
            (
                10,
                FPS.iter().position(|&n| n == s.fps).unwrap_or(2),
                &["60 FPS", "50 FPS", "30 FPS", "25 FPS", "20 FPS", "10 FPS"],
            ),
            (
                20,
                s.quality,
                &["Very High Quality", "High Quality", "Standard Quality"],
            ),
            (
                30,
                s.audio,
                &[
                    "No Audio",
                    "System Sound",
                    "Microphone",
                    "System Sound + Microphone",
                ],
            ),
            (
                40,
                s.cursor,
                &["Black Cursor", "White Cursor", "Yellow Cursor", "No Cursor"],
            ),
            (50, 0, &["Output Folder..."]),
            (51, 0, &["About"]),
        ];
        for &(base, selected, labels) in groups {
            if base != 1 {
                AppendMenuW(menu, MF_SEPARATOR, 0, None)?
            }
            for (i, label) in labels.iter().enumerate() {
                AppendMenuW(menu, MF_STRING, base + i, &HSTRING::from(*label))?
            }
            if labels.len() > 1 {
                CheckMenuRadioItem(
                    menu,
                    base as _,
                    (base + labels.len() - 1) as _,
                    (base + selected) as _,
                    MF_BYCOMMAND.0,
                )?
            }
        }
        let mut rc = RECT::default();
        GetWindowRect(hwnd, &mut rc)?;
        let id = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            rc.right - 32,
            rc.bottom - 6,
            None,
            hwnd,
            None,
        )
        .0;
        DestroyMenu(menu)?;
        Ok(id as _)
    }
}
pub fn folder(hwnd: HWND, current: &Path) -> Res<Option<PathBuf>> {
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dlg.SetOptions(dlg.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
            &HSTRING::from(current.as_os_str()),
            None,
        ) {
            dlg.SetFolder(&item)?
        }
        if let Err(e) = dlg.Show(Some(hwnd)) {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                return Ok(None);
            }
            return Err(e.into());
        }
        Ok(Some(take_path(
            dlg.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?,
        )?))
    }
}
