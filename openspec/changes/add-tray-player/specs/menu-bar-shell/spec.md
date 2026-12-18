# Spec Delta

## Purpose

Defines how the player exists on macOS: an icon in the menu bar with a small panel, and nothing else
on screen or in the Dock.

## ADDED Requirements

### Requirement: Menu bar only presence
The app SHALL show an icon in the macOS menu bar and SHALL NOT show a Dock icon or a main window, whether started from the terminal or as an `.app` bundle.

#### Scenario: App starts
- **WHEN** the user launches the app
- **THEN** an icon appears in the menu bar
- **AND** no icon appears in the Dock and no window opens

### Requirement: Panel toggles from the icon
A left click on the menu bar icon SHALL show the panel directly under the icon; a second left click SHALL hide it. The panel SHALL open without a visible delay because it is kept alive between openings.

#### Scenario: Open and close the panel
- **WHEN** the user left-clicks the icon while the panel is hidden
- **THEN** the panel appears under the icon within 100 ms
- **WHEN** the user left-clicks the icon again
- **THEN** the panel hides

#### Scenario: Panel hides on focus loss
- **WHEN** the panel is open and the user clicks anywhere outside it
- **THEN** the panel hides and playback continues

### Requirement: Icon shows playback and opens a menu
The icon SHALL show whether music is playing: a pause symbol while it plays, a play symbol otherwise. Its tooltip SHALL name the state and the current track. A right click (or Control-click) on the icon SHALL open a short menu without opening the panel: two lines with what the app uses, its processor share averaged since launch and its memory as Activity Monitor counts them, measured when the menu opens; Play or Pause, named after what it will do; Choose another browser; and Quit.

#### Scenario: Pause from the menu bar
- **WHEN** music is playing and the user right-clicks the icon and chooses Pause
- **THEN** playback pauses, the panel stays closed, and the icon changes to the play symbol

#### Scenario: Quit from the menu
- **WHEN** the user right-clicks the icon and chooses Quit
- **THEN** playback stops and the app exits

### Requirement: Missing external tools are reported
On start the app SHALL check that `yt-dlp` and `deno` are available. If any is missing, the panel SHALL name the missing tool and show the exact install command instead of the normal content.

#### Scenario: yt-dlp not installed
- **WHEN** the app starts and `yt-dlp` is not on the PATH
- **THEN** the panel shows that yt-dlp is missing and the command `brew install yt-dlp`

### Requirement: Ukrainian or English interface
Every text the app itself shows (tabs, buttons, empty and error states, messages, the icon's context menu, VoiceOver labels) SHALL be in Ukrainian when Ukrainian is the first language macOS gives the app, and in English otherwise. Headings that YouTube Music provides for the library and the home page SHALL be requested in the same language. Song, artist and playlist names SHALL stay as YouTube gives them.

#### Scenario: Panel in Ukrainian
- **WHEN** Ukrainian comes first among the languages set in macOS and the user opens the panel
- **THEN** the tabs, the player texts and the list states are in Ukrainian

#### Scenario: Panel in English
- **WHEN** another language comes first, or English is chosen for the app in System Settings, and the user opens the panel
- **THEN** the tabs, the player texts and the list states are in English

### Requirement: Interface never waits on the network
Network and subprocess work SHALL run off the UI thread; while data loads, the panel SHALL stay responsive and show a loading state.

#### Scenario: Slow network
- **WHEN** a playlist takes several seconds to load
- **THEN** the panel can still be scrolled, closed and reopened, and shows a loading indicator for that list
