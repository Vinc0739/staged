# Editor-Bestandsaufnahme (Task 23)

Stand vor Task 23, geprüft mit simulierter Eingabe (`#[gpui::test]`). Spalte
„Test“ nennt den Test, der den heutigen Zustand belegt. Rechtschreibprüfung
ist ausdrücklich nicht Teil dieses Tasks. Windows-Hinweise: AltGr ist dort
Strg+Alt; getippte Zeichen (`@ { [ \`) müssen eingefügt werden, nie einen
Befehl auslösen. CRLF-Dateien bleiben unverändert.

| Bereich | Funktion | Vorher | Jetzt | Test |
|---|---|---|---|---|
| Cursor | blinkt (530 ms, startet bei Eingabe als „an“) | geht nicht (starrer Strich) | geht | `cursor_blinks_and_resets_on_input` |
| Cursor | still bei Auswahl, „Bewegung reduzieren“, Einstellung aus | geht nicht | geht | `cursor_stays_solid_during_selection_reduced_motion_and_when_switched_off` |
| Cursor | Fokusverlust blendet aus, Caret im leeren Dokument | halb (Fokus ja, kein Test) | geht | `losing_focus_hides_the_cursor_and_the_empty_document_has_a_caret` |
| Cursor | Form Strich, Block, Unterstrich | geht nicht | geht | `cursor_shape_follows_the_setting` |
| Auswahl | Klick, Doppelklick Wort, Dreifachklick Zeile, Shift+Klick | geht | geht | `mouse_click_double_and_triple_click_select` |
| Auswahl | Ziehen über Zeilen | halb (nur solange die Maus über dem Editor bleibt) | geht (fensterweit) | `drag_selects_across_lines_and_beyond_the_editor` |
| Auswahl | Auto-Scrollen am Rand beim Ziehen | geht nicht | geht | `dragging_at_the_edge_scrolls_automatically` |
| Auswahl | markierten Text ziehen (verschieben, Alt kopiert) | geht nicht | geht | `dragging_selected_text_moves_it_and_alt_copies` |
| Bewegung | Zeichen, Wort, Zeile, Dokument, Spaltenmerker | geht | geht | `cursor_moves_by_character_word_line_and_document`, `up_and_down_keep_the_column_across_lines` |
| Bewegung | Seite hoch/runter (um eine Ansichtshöhe) | geht, Position bisher nicht geprüft | geht | `page_up_and_down_move_by_one_viewport` |
| Auswahl | Umschalt+Pfeile, Alles auswählen | geht, ungeprüft als eigene Zeile | geht | `cursor_moves_by_character_word_line_and_document`, `registered_editor_commands_work_through_the_action_registry` |
| Löschen | Rücktaste, Entf, Wort davor/danach löschen, Auswahl löschen | geht | geht | `delete_keys_remove_characters_words_and_selection` |
| Einrückung | Tab, Umschalt+Tab (Liste, mehrere Zeilen) | geht | geht | `tab_indents_lists_and_selected_lines_shift_tab_outdents` |
| Scrollen | Mausrad / Trackpad | geht (GPUI), ungetestet | geht | `mouse_wheel_scrolls_and_shows_the_scrollbar_only_meanwhile` |
| Scrollen | Scrollleiste beim Scrollen sichtbar, ziehbar | geht nicht | geht | dito |
| Scrollen | Cursor wird ins Bild gescrollt | geht | geht | `the_cursor_is_scrolled_into_view` |
| Umbruch | `editor.wrap` wirkt | geht nicht (Einstellung ohne Wirkung) | geht | `wrap_setting_changes_layout` |
| Umbruch | ohne Umbruch: Cursor scrollt seitlich ins Bild, Umschalt+Rad und waagerechtes Rad | geht nicht (erst in Fix-Runde 1) | geht | `without_wrap_the_cursor_scrolls_sideways_into_view` |
| Undo | gruppiertes Undo/Redo, Pause trennt, IME ein Schritt | geht | geht | `typing_through_the_input_handler_with_undo_redo`, `a_pause_in_typing_splits_undo_groups` |
| Zwischenablage | Kopieren, Ausschneiden, Einfügen mit Auswahl | geht | geht | `clipboard_copy_cut_and_paste` |
| Zwischenablage | ohne Auswahl: Zeile kopieren / ausschneiden | geht nicht (tat nichts) | geht | `copy_and_cut_without_selection_take_the_line` |
| Zwischenablage | Einfügen ohne Formatierung; Adresse über Auswahl wird Link | geht nicht | geht | `paste_url_over_selection_makes_link` |
| IME | Komposition, Bestätigung, Umschalten | geht | geht | `ime_composition_marks_replaces_and_commits` |
| Zeilen | verschieben (Alt+Hoch/Runter), duplizieren, löschen | geht nicht | geht | `move_line_up_down_duplicate_and_delete_keep_the_cursor` |
| Zeilen | Einrücken / Ausrücken, Tab in Listen | geht | geht | `tab_indents_lists_and_selected_lines_shift_tab_outdents` |
| Zeichen | Auswahl mit `*_\`[("` umschließen | geht nicht | geht | `typing_open_bracket_wraps_selection` |
| Zeichen | Klammern/Anführungszeichen automatisch schließen, überschreiben, Rücktaste | geht nicht | geht | `auto_close_overtypes` |
| Markdown | Fett, Kursiv, Link, Überschrift-Ebenen (Befehle) | geht nicht | geht | `markdown_shortcuts_bold_italic_link_and_headings` |
| Markdown | Aufgabe `- [ ]` per Klick und Strg+Enter | geht nicht | geht | `checkbox_toggle` |
| Markdown | Listenfortsetzung | geht | geht | `enter_continues_lists_and_empty_item_ends_them` |
| Suchen | Suchen/Ersetzen, Optionen, Zähler, Hervorhebung, F3 | geht nicht | geht | `find_highlights_all_and_counts`, Modultests `editor::find` |
| Suchen | Tippen springt zum ersten Treffer ab dem Cursor, Enter/F3 weiter, Umschalt+Enter zurück, Esc stellt ohne Treffer die Auswahl wieder her | halb (Editor folgte der Suche nicht) | geht | `find_starts_at_the_caret_goes_on_with_enter_and_escape_restores` |
| Suchen | Felder mit Cursor, Entf, Wortlöschen, Auswahl, Einfügen, IME/AltGr | halb (nur Anhängen und Rücktaste) | geht (`ui::text_field`) | `find_fields_edit_like_text_fields`, Modultests `ui::text_field` |
| Suchen | Regex `^`/`$` je Zeile (auch CRLF), Ganzes Wort an Satzzeichen, Umbruch in der Ersetzung | halb | geht | Modultests `editor::find` |
| Suchen | Alle ersetzen ist ein Undo-Schritt | geht nicht | geht | `replace_all_is_one_undo_step` |
| Suchen | ungültiger Regex zeigt Hinweis | geht nicht | geht | `regex_find_invalid_pattern_shows_message_not_panic` |
| Menü | Kontextmenü im Editor | geht nicht | geht | `the_editor_context_menu_offers_clipboard_format_and_find` |
| Status | Wort- und Zeichenzahl live | halb (nur Wörter) | geht | `app::tests` (Statusleiste), `statusbar::tests` |
| Windows | AltGr (`@ { [`) löst keinen Befehl aus, Zeichen werden eingefügt | ungeprüft | geht (GPUI bevorzugt Zeicheneingabe, Klammern schließen sich) | `altgr_characters_never_trigger_commands` |
| Windows | CRLF bleibt, neue Zeilen und Einfügen mit CRLF | halb (neue Zeilen waren LF, Mischformat) | geht | `crlf_files_round_trip_and_new_lines_keep_crlf`, `buffer::tests` |

## Bewusste Abweichungen und offene Punkte

- Strg+B und Strg+K gehören Seitenleiste und Befehlspalette (global); Fett
  liegt auf Strg+Umschalt+B, Kursiv auf Strg+I, Link auf Strg+Umschalt+L. Die
  Standardbelegung ist konfliktfrei (Test der Keymap). Überschriften
  1 bis 6 haben kein Standardkürzel, weil Strg+1/Strg+2 den Fokus wechseln;
  sie stehen in Palette, Kontextmenü und lassen sich belegen.
- „Bewegung reduzieren: System“ kann GPUI nicht abfragen; nur „An“ stoppt das Blinken.
- Die Eingabefelder (`ui::text_field`) haben kein Undo und keine Mausauswahl; Klick setzt nur den Fokus.
- „Bewegung reduzieren: System“ bleibt offen (siehe oben).
