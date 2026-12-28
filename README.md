# Lepszy Alt+Tab

Czytelniejszy przełącznik okien dla Windows 11, napisany w Ruście. Działa w tle i zastępuje systemowe Alt+Tab.

## Uruchomienie

Pobierz paczkę z [najnowszego wydania](https://github.com/Adamki333/better-alt-tab/releases/latest), rozpakuj ją w stałe miejsce i otwórz `LepszyAltTab.exe`.
Program nie jest podpisany cyfrowo, więc Windows może pokazać ostrzeżenie SmartScreen.
 Obok zegara pojawi się ikona dwóch okien, a pod nią menu z ustawieniami.
Aby program startował sam, zaznacz tam **Uruchamiaj razem z Windows**. Po przeniesieniu pliku zaznacz tę opcję ponownie.

## Klawisze

Przytrzymaj **Alt** i użyj:

| Klawisz | Działanie |
|---|---|
| Tab / Shift+Tab, ← → | następny / poprzedni program |
| ` (nad Tab), ↑ ↓ | następne / poprzednie okno wybranego programu |
| litery | wyszukiwanie po tytule i nazwie programu, bez polskich znaków |
| 1–9 | przejście od razu do programu o tym numerze |
| Delete | zamknięcie zaznaczonego okna |
| Esc | anulowanie |

Puszczenie Alt przełącza na zaznaczone okno. Szybkie Alt+Tab wraca do poprzedniego programu,
a szybkie Alt+` do poprzedniego okna tego samego programu.
Myszą: kliknięcie wybiera, środkowy przycisk lub ✕ zamyka okno.

## Wygląd i rustyfiles

Oba panele są ze szkła HyperGlass, tego samego co dok [rustyfiles](https://github.com/gelenmedya/rustyfiles)
(kopia biblioteki `rf-glass`, licencja MIT, w `vendor/rf-glass`). Gdy szkło nie może działać, pojawia się zwykłe ciemne lub jasne tło.

Jeśli rustyfiles jest na komputerze, przełącznik przejmuje też jego motyw, kolory, czcionkę, wielkość tekstu
i ustawienia szkła z pliku `%LOCALAPPDATA%\rustyfiles-addons\look.json`. Zmiany widać przy następnym Alt+Tab.
Przy materiale „Solid” panele są bez szkła. Bez rustyfiles obowiązuje motyw i kolor akcentu Windows.
W rustyfiles zostaw wyłączony jego własny przełącznik Alt+Tab (`shell_own_switcher`), bo oba reagują na te same klawisze.

## Ograniczenia

- Gdy aktywny jest program uruchomiony jako administrator, Windows nie przekazuje nam klawiszy i działa wtedy zwykłe Alt+Tab.
- Lista obejmuje tylko okna z bieżącego pulpitu wirtualnego.
- Okna zminimalizowane mają zamiast podglądu dużą ikonę.

## Usunięcie

Odznacz autostart, wybierz **Zakończ** i usuń folder. Ustawienia są w rejestrze: `HKCU\Software\LepszyAltTab`.

## Budowanie

Potrzebny jest Rust w wersji `x86_64-pc-windows-gnu`. Visual Studio ani MinGW nie są wymagane.
Buduj zawsze przez `build.ps1`: samo `cargo build` użyje linkera, z którym program się nie uruchamia (opis w `tools/dlltool.rs`).

```powershell
./build.ps1 -Test
```

| Plik | Zawartość |
|---|---|
| `src/hook.rs` | przechwytywanie klawiatury |
| `src/winlist.rs` | lista okien, kolejność, nazwy, wyszukiwanie |
| `src/app.rs` | przebieg przełączania |
| `src/layout.rs` | rozmiary i położenie elementów |
| `src/render.rs` | rysowanie |
| `src/icons.rs` | wczytywanie ikon w tle |
| `vendor/rf-glass` | szkło z rustyfiles |
| `src/tray.rs`, `src/settings.rs` | menu, ustawienia, wygląd (także z rustyfiles) |

## Licencja

MIT, Copyright (c) 2026 Adam Kluczyński. Treść w pliku `LICENSE`.
Szkło w `vendor/rf-glass` pochodzi z rustyfiles i ma własną licencję MIT (Özer Güzel).
