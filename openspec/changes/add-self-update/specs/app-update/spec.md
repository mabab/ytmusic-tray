# Spec Delta

## ADDED Requirements

### Requirement: Newer releases are found without nagging
The app SHALL check the project's latest GitHub release one minute after launch and then every 24 hours, and SHALL treat a release as newer only when its version is numerically greater than the running one. A failed check SHALL show nothing.

#### Scenario: A newer release exists
- **WHEN** the latest release is v0.1.4 and the app runs 0.1.3
- **THEN** the menu bar icon becomes an arrow up in a filled circle, and its tooltip and VoiceOver label say that 0.1.4 is available
- **AND** the panel shows that version 0.1.4 is available and that 0.1.3 is installed, with Download and Not now
- **AND** the menu shows "Download version 0.1.4", which starts the update and opens the panel

#### Scenario: No network
- **WHEN** the check fails
- **THEN** nothing is shown and the next check runs a day later

#### Scenario: Not now
- **WHEN** the person clicks Not now
- **THEN** the offer disappears and the icon shows playback again until the app is launched again

### Requirement: The installed version is always visible
The menu SHALL show the app's name and version as its first line.

#### Scenario: Which version runs
- **WHEN** the person opens the menu
- **THEN** its first line reads "Дзиґа 0.1.4" for version 0.1.4

### Requirement: An update is installed only after a click and only when signed by the owner
The app SHALL NOT install anything without the person clicking Download. It SHALL install the downloaded app only if it satisfies the running app's designated code-signing requirement and its version equals the release's and is newer than the running one.

#### Scenario: One-click update
- **WHEN** the person clicks Download and the archive passes both checks
- **THEN** the new version replaces the installed one in place and starts, without asking for a password

#### Scenario: A forged or old archive
- **WHEN** the archive is signed by another certificate, is unsigned, or holds an older version
- **THEN** the installed version stays untouched and the panel says the update could not be verified

### Requirement: A failed update changes nothing
Any failure while downloading, unpacking, verifying or swapping SHALL leave the installed version in place and SHALL show a short reason in the panel.

#### Scenario: Download breaks off
- **WHEN** the download fails halfway
- **THEN** the running version keeps working and the panel shows the reason with Try again

### Requirement: A copy the person does not own updates through the release page
When the installed bundle is not owned by the person or its folder is not writable, Download SHALL open the release page in the browser instead of installing. The installer SHALL give the bundle to the person only when they are an administrator.

#### Scenario: Installed by an older installer
- **WHEN** the bundle belongs to root and the person clicks Download
- **THEN** the release page opens and nothing is replaced
