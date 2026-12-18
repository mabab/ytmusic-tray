# Spec Delta

## Purpose

Signs the player into the owner's YouTube Music account by reusing the session of the browser they
choose, keeps that session usable, and keeps it from leaking.

## ADDED Requirements

### Requirement: Sign in with a chosen browser
When no browser has been chosen, the panel SHALL ask which installed browser the owner is signed in to YouTube in, listing those of Chrome, Safari, Firefox, Arc, Brave, Edge, Vivaldi and Opera that are installed. Choosing one SHALL read that browser's YouTube cookies, use them as the session and remember the choice.

#### Scenario: First sign-in
- **WHEN** the user is signed in to YouTube in Chrome and chooses Chrome
- **THEN** macOS may ask once for access to Chrome's key in Keychain
- **AND** after access is granted the panel shows the user's playlists

#### Scenario: Browser without YouTube
- **WHEN** the chosen browser has no YouTube session
- **THEN** the panel says to sign in to YouTube in that browser and shows the browser choice again

#### Scenario: Keychain access denied
- **WHEN** the user denies the Keychain prompt of a Chromium browser
- **THEN** the panel says access to that browser's cookies was denied and shows the browser choice again

#### Scenario: Choosing another browser
- **WHEN** the user chooses "Choose another browser" in the icon's menu
- **THEN** the app forgets the choice and the session and the panel asks for a browser again

### Requirement: Full Disk Access step
When macOS privacy protection keeps the app out of the chosen browser's data, the panel SHALL open by itself with a Full Disk Access step before any Keychain prompt, offer to open that settings list and a tile of the app to drag into it, and go on to sign in by itself once the access is granted.

#### Scenario: First start without Full Disk Access
- **WHEN** the user chooses a browser and macOS keeps the app out of its data
- **THEN** the panel shows the Full Disk Access step and stays above other windows
- **AND** once the user grants the access the app signs in without a button press

### Requirement: Session read automatically
On every start the app SHALL read the session from the remembered browser without a button press.

#### Scenario: Restart while signed in
- **WHEN** the app restarts and the user is still signed in to YouTube in the chosen browser
- **THEN** the panel shows the library without asking to sign in

### Requirement: Session refresh on rejection
When YouTube rejects a request as signed out, the app SHALL re-read the session from the chosen browser once and retry. If the retry is rejected too, the app SHALL return to the signed-out state.

#### Scenario: Cookies rotated by Google
- **WHEN** a library request is rejected as signed out and the browser holds a newer session
- **THEN** the request is retried with the newer session and succeeds without user action

#### Scenario: Session gone
- **WHEN** the retry is rejected as well
- **THEN** the panel shows the browser choice with a note that the session ended, and playback of the current track continues

### Requirement: Session is never stored or logged
The session SHALL live only in the app's memory. It SHALL NOT be written to disk in plain text and SHALL NOT appear in logs. A cookie file a subprocess needs SHALL be readable only by the user, SHALL be deleted as soon as the subprocess exits, and SHALL NOT outlive the app: quitting stops such subprocesses and deletes their files, and the next start deletes any a crash left. Only the choice of browser is saved.

#### Scenario: Inspecting disk and logs
- **WHEN** the app has been signed in and playing for a while
- **THEN** no file under the user's home outside the browser's own profile contains YouTube cookie values
- **AND** the app's log files contain no cookie values or authorization headers

#### Scenario: Quit during an extraction
- **WHEN** the user quits while a stream link is being prepared
- **THEN** no cookie file remains after the app has exited

### Requirement: Single account
The app SHALL use the account the chosen browser's default profile is signed in to and SHALL NOT offer account or profile selection.

#### Scenario: Normal use
- **WHEN** the user signs in
- **THEN** the library, likes and Premium status are those of that profile's account
