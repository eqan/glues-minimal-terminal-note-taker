#[macro_use]
mod tester;
use tester::Tester;

use color_eyre::Result;
use glues_tui::input::{Input, KeyCode};
use tui_textarea::CursorMove;

#[tokio::test]
async fn editor_keymap_overlay_in_insert_mode() -> Result<()> {
    let mut t = Tester::new().await?;
    t.open_local().await?;

    // open first note and enter insert mode
    t.open_first_note().await?;
    t.press('i').await;

    // show editor keymap (Ctrl+h)
    t.ctrl('h').await;
    t.draw()?;
    snap!(t, "editor_keymap_open");

    // any key closes overlay
    t.press('x').await;
    t.draw()?;
    snap!(t, "editor_keymap_closed");

    Ok(())
}

#[tokio::test]
async fn insert_typing_and_escape() -> Result<()> {
    let mut t = Tester::new().await?;
    t.open_local().await?;
    t.open_first_note().await?;

    t.press('i').await;
    t.draw()?;
    snap!(t, "insert_mode");

    t.type_str("Hello").await;
    t.draw()?;
    snap!(t, "inserted_text");

    // escape back to normal
    t.key(KeyCode::Esc).await;
    t.draw()?;
    snap!(t, "back_to_normal");

    Ok(())
}

#[tokio::test]
async fn ctrl_p_moves_cursor_up_in_insert_mode() -> Result<()> {
    let mut t = Tester::new().await?;
    t.open_local().await?;
    t.open_first_note().await?;

    let editor = t.app.context_mut().notebook.get_editor_mut();
    editor.select_all();
    editor.insert_str("first\nlater");
    editor.move_cursor(CursorMove::Jump(1, 5));

    t.press('i').await;
    t.ctrl('p').await;

    assert_eq!(t.app.context_mut().notebook.get_editor().cursor(), (0, 5));
    assert!(!t.app.context_mut().notebook.markdown_preview);
    Ok(())
}

#[tokio::test]
async fn bracketed_terminal_paste_inserts_text_in_insert_mode() -> Result<()> {
    let mut t = Tester::new().await?;
    t.open_local().await?;
    t.open_first_note().await?;
    t.press('i').await;

    let paste = Input::Paste("pasted text".to_owned());
    let action = t.app.context_mut().consume(&paste).await;
    t.app.handle_action(action, paste).await;

    assert!(
        t.app
            .context_mut()
            .notebook
            .get_editor()
            .lines()
            .join("\n")
            .contains("pasted text")
    );
    assert!(
        t.app
            .context_mut()
            .notebook
            .editors
            .values()
            .any(|item| item.dirty)
    );
    Ok(())
}
