# The words of the front end's own literals: the labels, tooltips, prompts and titles that QML shows. Each entry
# is read by `text::ui` through `Words.text(id)`, or through `Words.phrase(id, count, text, other)` when it has a value:
# `$count` chooses a plural form and is not shown; `$text` and `$other` are shown as they are, so a number is passed
# as text (Fluent may group its digits). The ids start with `ui-`; a test checks that every id the QML uses is here.
# Spacing that must survive is written in the QML around the word, not in the entry.

# The filter bar
ui-any = Any
ui-with-duplicates = With duplicates
ui-without-duplicates = Without duplicates
ui-not-marked = Not marked
ui-marked-not-a-border = Marked not a border
ui-min = min
ui-max = max
ui-date-format = YYYY-MM-DD
ui-type = Type
ui-rating = Rating
ui-unrated = Unrated
ui-verdict = Verdict
ui-verdict-unjudged = Unjudged
ui-verdict-reject = Reject
ui-verdict-maybe = Maybe
ui-verdict-pick = Pick
ui-fix = Fix
ui-needs-work = Needs work
ui-not-marked-for-work = Not marked for work
ui-extension = Extension
ui-shape = Shape
ui-size-mb = Size (MB)
ui-megapixels = Megapixels
ui-duration-s = Duration (s)
ui-taken = Taken
ui-modified = Modified
ui-duplicates = Duplicates
ui-import = Import
ui-borders = Borders
ui-review = Review
ui-name = Name
ui-save-crops = Save cropped copies ({ $text })…
ui-crop-tooltip = Copies of the listed files with their borders cut off, in a folder you choose (the originals stay as they are). JPEGs are cropped losslessly; their left and top cuts move inward to the next 8 or 16 px block.
ui-cut-originals = Cut borders from originals…
ui-cut-tooltip = Rewrites the listed originals with their borders cut off, in place. No backup copy is kept. JPEGs are re-encoded at their own quality; TIFFs are re-encoded losslessly with their metadata kept; lossy WebPs stay lossy. Files with nothing to cut, or a format that isn't cut, are skipped.
ui-cut-borders = Cut borders
ui-cut-borders-title = Cut borders from the originals?
ui-cut-borders-question = Cut the borders off { $text } { $count ->
    [one] file?
   *[other] files?
} { $count ->
    [one] Its original will be rewritten in place.
   *[other] Their originals will be rewritten in place.
} No backup copy is kept.
ui-contains = contains…

# The grid's empty state. The sentence is defined once, so the grid's message and any other
# place that says it cannot drift apart. The library panel has its own short form (ui-no-folders-yet).
ui-no-folders-in-library = No folders in the library yet.
ui-no-folders =
    { ui-no-folders-in-library }
    Add one with Library… (top right).
ui-nothing-matches = Nothing here matches the filters.
ui-nothing-importing = Nothing here yet: the library is being imported.
ui-no-images = No images here.
ui-listing-failed = The images here couldn't be read.
ui-grid-position = file ≈ { $text } of { $other }
# The same while more files are being read ($other: the files loaded)
ui-grid-position-growing = file ≈ { $text } of { $other } so far

# The viewer's info line
ui-real-size = [real size]
ui-loupe = [loupe 10×]
ui-turning = — turning…
ui-original-unavailable = — original unavailable
ui-player-error = — { $text }
ui-player-error-open = Could not open this file
ui-player-error-format = This file's format is not supported
ui-player-error-playback = Playback failed

# The library panel
ui-library-folders = Library folders
ui-library-intro = Images in these folders and their subfolders are imported in the background. Removing a folder deletes its images from the catalog, ratings, verdicts, fix marks and thumbnails included; the files on disk are not touched.
ui-remove = Remove
ui-remove-folder-title = Remove this folder from the library?
ui-remove-folder-question = Its images are deleted from the catalog, with their ratings, verdicts, fix marks, analyses and thumbnails. The files on disk are not touched, and the folder can be added again later.
ui-removal-heading = Being removed
ui-settings-heading = Settings
ui-removal-removing = removing
ui-removal-kept = kept: a change is waiting to be written
ui-discard-removal = Discard
ui-discard-removal-title = Discard this removal?
ui-discard-removal-question = The changes not yet written into its files are given up, and their temporary copies are deleted. The files they were being written into may be left partly written.
ui-discard-removal-confirm = Discard changes
ui-no-folders-yet = No folders yet.
ui-write-files = Write ratings and turns into the files too (where the format allows); verdicts and fix marks stay in the catalog
ui-write-files-tooltip = Ratings are always kept in the catalog. With this on, they also go into the image files (XMP), so other programs see them; turns rotate the files losslessly.
ui-detect-borders = Detect borders in the background
ui-detect-borders-tooltip = Finds the borders of each image, for cropping them off and the border filters. Off: no new borders are found; the ones found stay.
ui-detect-duplicates = Find duplicates in the background
ui-detect-duplicates-tooltip = Hashes each image and pairs it with the others, for the duplicates views. Off: new images are not hashed or paired, and the hashes left out are made when it is back on.
ui-thumb-cache = Keep thumbnails in the cache
ui-thumb-cache-tooltip = Off: every thumbnail is decoded from its original each time it is shown, which is slower, and no new placeholders are made. What the cache holds is kept, and it is used again when this is on.
ui-borders-disabled = Border detection is off. Turn it on in the Library panel.
ui-duplicates-disabled = Duplicate detection is off. Turn it on in the Library panel.
ui-clear-filters = Clear filters
# The panel's header: every filter off at once, and one filter's clear button, named for its filter ("Clear Type").
ui-clear-all = Clear all
ui-clear-named = Clear { $text }
# The extensions past the twelve most common: all of them, with their number.
ui-show-all = Show all ({ $text })
ui-search-filters = Search filters
# The panel's style switch and the seven styles (saved as the setting `filter_style`).
ui-filter-style = Style
ui-style-lines = One line per filter
ui-style-split = Two-part panel
ui-style-icons = Icons and swatches
ui-style-bars = Count bars
ui-style-rows = Folder-tree rows
ui-style-menus = Drop-down menus
ui-style-search = Search and tags
# The line that says the rejected files are shown too, with its clear button.
ui-rejected-shown-too = Rejected shown too
ui-subfolders = Subfolders
ui-options-borders-disabled = A view or a start option uses borders, and border detection is off, so it was left out. Turn it on in the Library panel.
ui-nothing-to-crop = No file in the list has borders to crop.
ui-add-folder = Add folder…
ui-rescan-all = Rescan all
ui-rescan-folder = Rescan
ui-close = Close
ui-inbox-title = Inbox
# The task indicator's card title, and the line it says above the rows.
ui-task-title = Background work
ui-inbox-empty = Nothing to tell
ui-inbox-clear = Clear all
ui-inbox-clear-question = Dismiss every notice?
ui-inbox-clear-keep = Keep
ui-close-tooltip = Close (Esc)
ui-inbox-copy = Copy
ui-inbox-dismiss = Dismiss
ui-inbox-retry = Retry
# Shows a pass's failed files: the inbox's button, and the status bar's link to them (the pass line's words are pass-failed)
ui-inbox-show-files = Show the failed files
ui-inbox-reveal = Reveal
# A ledger's entry lists its newest failed files: how many it holds ($text) and how many are listed ($other)
ui-inbox-more = The newest { $other } of { $text } files
# The scans' ledger lists its folders: how many it holds ($text) and how many are listed ($other)
ui-inbox-more-folders = { $other } of { $text } folders
# A ledger's list when it couldn't be read ($text: why); while it is read, the shared ui-loading
ui-inbox-unreadable = The list couldn't be read: { $text }
# The pass's "N failed" when the inbox doesn't list its ledger (not yet recorded, or dismissed): plain text, this its tooltip
ui-failed-not-listed = Not listed in the inbox
# The log view (dev mode): its button in the status bar, which is also its title, and what it shows with no record
ui-log = Log
ui-log-empty = Nothing logged yet
# The letters that mark a record's level in the log view: error, warn, info, debug and trace
ui-log-level-error = E
ui-log-level-warn = W
ui-log-level-info = I
ui-log-level-debug = D
ui-log-level-trace = T
ui-log-level-name-error = Error
ui-log-level-name-warn = Warning
ui-log-level-name-info = Info
ui-log-level-name-debug = Debug
ui-log-level-name-trace = Trace
# The level filter's label; each level's check box is its letter above
ui-log-levels = Levels
ui-log-show-snapshots = Show snapshots
# The run selector's label; a run is its file name, and this process's own run is marked
ui-log-run = Run
ui-log-run-current = (this run)
# "Delete older runs": the button, then its confirmation with how many dead run files it would delete ($text)
ui-log-delete-older = Delete older runs
ui-log-delete-confirm = Delete { $text } older dead run files? Live and unknown runs stay.
# The session's verbosity: its label, and its three choices (the log's directives, for this session only)
ui-log-verbosity = Verbosity (this session only)
ui-log-verbosity-default = Default
ui-log-verbosity-debug = Debug
ui-log-verbosity-trace = Trace
# The window is a byte range of the file, so its position and length are approximate; with no session record, times are UTC
ui-log-approximate = approximate
ui-log-times-utc = Times are UTC: this run has no session record

# The window and its dialogs
ui-app-name = Photo Gallery
ui-window-title = Photo Gallery — { $text }
ui-save-view-title = Save the current view
ui-all-folders = All folders
# The folder tree's row of the files directly in a drive root (D:\, /), which no folder holds.
ui-drive-roots = Drive roots
ui-and-subfolders = and subfolders
ui-view-name = Name (one already saved is replaced)

# The rating bar
ui-find-similar-tooltip = Find similar images on Yandex
ui-unmark-not-border = Marked not a border: unmark (N)
ui-not-a-border = Not a border (N)
ui-turn-left = Turn left (R)
ui-turn-right = Turn right (Shift+R)
ui-stars = { $count ->
    [0] Unrated (0)
    [one] { $text } star ({ $text })
   *[other] { $text } stars ({ $text })
}

# The status bar
ui-pause = Pause
ui-resume = Resume
# A lane's own pause, named for its drive (`$text`): the accessible name of its row's button
ui-pause-lane = Pause { $text }
ui-resume-lane = Resume { $text }

# The top bar
ui-sort-name = By name
ui-sort-file-type = By file type
ui-sort-file-size = By file size
ui-sort-modified = By date modified
ui-sort-taken = By date taken
ui-sort-created = By date created
ui-sort-rating = By rating
ui-sort-megapixels = By megapixels
ui-sort-width = By width
ui-sort-height = By height
ui-sort-aspect-ratio = By aspect ratio
ui-sort-duration = By duration
ui-sort-frames = By frames
ui-sort-verdict = By verdict
ui-sort-border-depth = By border depth
ui-sort-descending = Descending (click for ascending)
ui-sort-ascending = Ascending (click for descending)
ui-loading = Loading…
ui-files = { $count ->
    [one] { $text } file
   *[other] { $text } files
}
ui-files-of = { $text } of { $other } files
# The same while the list is read ($text: all its files; $other: how much is read, in percent), and before its length is known
ui-files-reading = { $text } files · reading { $other }%
ui-files-reading-unknown = … files · reading
# The same under a filter ($text: the matches found so far)
ui-matches-reading = { $text } matches so far · reading { $other }%
ui-matches-reading-unknown = { $text } matches so far · reading
# A sorted list is read whole before any of it shows ($text: how much is read, in percent): in the top bar over the list
# before it, and in the empty grid
ui-reading-to-sort = Reading the list to sort it… { $text }%
# The read failed part of the way ($other: all the list's files, when that was known), before the button "Try again"
ui-files-incomplete = { $text } of { $other } files · the rest couldn't be read
ui-files-incomplete-unknown = { $text } files · the rest couldn't be read
ui-matches-incomplete = { $text } matches · the rest couldn't be read
# The rejected files the hide leaves out of the list, after its count: "3 rejected files hidden" (the top bar's button,
# and the empty list's).
ui-rejected-hidden = { $count ->
    [one] { $text } rejected file hidden
   *[other] { $text } rejected files hidden
}
# The button that lists the rejected files too (the hide off), named on its tooltip.
ui-show-rejected-too = Show rejected too
ui-include-subfolders = Include subfolders
ui-filters = Filters
ui-filters-count = Filters ({ $text })
# The viewer's counter: the item's place and the list's count, both as numbers (`words.count`).
ui-viewer-counter = { $text } / { $other }
# A Yandex group's header: its title and how many results it holds.
ui-group-count = { $text } ({ $other })
ui-filters-tooltip = Filter by type, extension, rating, verdict, fix mark, size, date, duplicates… (F)
ui-library = Library…
ui-size = Size
# The sort box in the top bar, for a screen reader's name (its entries say what it sorts by).
ui-sort = Sort
# The two ends of a range field, for a screen reader's name (the field's label comes first).
ui-range-from = from
ui-range-to = to
# The video's position and volume sliders, for a screen reader's name.
ui-position = Position
ui-volume = Volume
ui-px = px

# The video transport
ui-play-pause = Play / pause (K)
ui-mute = Mute (M)

# The views menu
ui-views = Views ▾
ui-save-current-view = Save current view…
ui-delete = Delete
ui-delete-view = Delete view
ui-delete-view-title = Delete this saved view?
ui-delete-view-question = The view is removed from the saved views. Nothing in the library changes.

# The Yandex panel and preview
ui-select-none = Select none
ui-select-all = Select all

# The app's own folder dialog (where the system's dialog is not used)
ui-choose-folder-title = Choose a folder
ui-folder-up = Up
ui-folder-picker-empty = No folders in this folder.
ui-choose = Choose
ui-choose-here = Choose this folder
ui-cancel = Cancel
ui-save = Save
ui-find-similar-yandex = Find similar on Yandex
ui-save-picked = Save { $text } { $count ->
    [one] image…
   *[other] images…
}
ui-other-sizes = Other sizes of this photo
ui-similar-images = Similar images
ui-no-results = No results.
ui-yandex-hint = Double-click a result to see it at full size.
ui-open-in-browser = Open in browser
ui-mark-unavailable = Mark as unavailable
ui-open-unavailable-folder = Open unavailable pictures folder
ui-other-size = Other size { $text } of { $other }
ui-similar-image = Similar image { $text } of { $other }
ui-loading-percent = Loading… { $text }%
ui-cannot-decode = Can't load or decode it; saving may still work.
ui-animation-error = The animation can't be played; the still is shown.
ui-picked = Picked ✓
ui-pick = Pick
ui-fit = Fit
ui-fit-undecodable = — this file cannot be decoded
ui-fit-rewriting = — the file is being written; try again shortly
ui-region-failed = — this part couldn't be shown
ui-one-to-one = 1:1
ui-back = Back
# The key hints: each label of the grid's and the viewer's hint line (`keys::Hint`) has a key and, for most, a label after it.
# A line's text joins a key and its label with a space; the viewer's line shows each key as a chip.
ui-hint-separator = { " · " }
ui-hint-select-key = Click
ui-hint-select-label = to select
ui-hint-view-key = double-click, Enter or Space
ui-hint-view-label = to view
ui-hint-rate-key = 0, 5
ui-hint-rate-label = rate
ui-hint-turn-key = R / Shift+R
ui-hint-turn-label = turn
ui-hint-arrows-key = arrows
ui-hint-arrows-label = move
ui-hint-filters-key = F
ui-hint-filters-label = filters
ui-hint-borders-key = B
ui-hint-borders-label = borders
ui-hint-not-border-key = N
ui-hint-not-border-label = not a border
ui-hint-resize-key = Ctrl+wheel or Ctrl+/−
ui-hint-resize-label = resize
ui-hint-step-key = ← →
ui-hint-step-label = step
ui-hint-play-key = K
ui-hint-play-label = play/pause
ui-hint-mute-key = M
ui-hint-mute-label = mute
ui-hint-seek-key = J · L
ui-hint-seek-label = seek 5 s
ui-hint-volume-key = + −
ui-hint-volume-label = volume
ui-hint-pick-key-viewer = ↑
ui-hint-pick-label = pick
ui-hint-reject-key-viewer = ↓
ui-hint-reject-label = reject
ui-hint-turn-back-key = R ⟲
ui-hint-turn-on-key = Shift+R ⟳
ui-hint-zoom-key = pinch or + −
ui-hint-zoom-label = zoom
ui-hint-one-to-one-key = double-click
ui-hint-one-to-one-label = 1:1
ui-hint-real-size-key = Z
ui-hint-real-size-label = real size
ui-hint-loupe-key = L
ui-hint-loupe-label = loupe
ui-hint-find-similar-key = S
ui-hint-find-similar-label = similar pictures
ui-hint-hide-key = H
ui-hint-hide-label = hide
ui-hint-close-key = Esc
ui-hint-close-label = close
# The verdict and fix buttons of the viewer's rating bar. A lit verdict button clears.
ui-pick-tooltip = Pick (4, ↑)
ui-reject-tooltip = Reject (1, ↓)
ui-maybe-tooltip = Maybe (2)
ui-clear-verdict-tooltip = Clear the verdict
ui-fix-tooltip = Needs work (3)
ui-clear-fix-tooltip = Clear the needs-work mark (3)
# The line's tag for a rejected photo (the Hud's info line).
ui-rejected-tag = Rejected
ui-details-unavailable = Details unavailable
ui-count-pending = …
# A count that could not be read: a failed mark where the number would be (the choices and the total).
ui-count-failed = !
ui-folders-unreadable = The folders couldn't be read
ui-dev-reload-failed = The QML did not load. Fix the file and save it, and the window loads again, or quit.
ui-quit = Quit
# The window while the app opens, when that takes a while: how long it has taken, what closing the window does, and what is
# shown once it is closed
ui-preparing-elapsed = { $text } so far
ui-preparing-safe = This can take a while. Closing the window is safe: the next start carries on from here.
ui-closing = Closing…
# The window when the app did not open: its heading, and what can be done about it
ui-open-failed = Photo Gallery couldn't open your library
ui-try-again = Try again
ui-open-folder = Open folder
# The selection's status line: the item's info, then its rating symbol
ui-selection-line = { $text }{ "   " }{ $other }
# A volume that is not online, as its grid tooltip: the drive's name (when the records know it) is wrapped in isolation marks
# so it reads the same in a right-to-left line. "Unavailable" here is a volume whose mount cannot be read (locked or unreadable).
ui-volume-offline = Its drive isn't connected
ui-volume-offline-named = { "⁨" }{ $text }{ "⁩" } isn't connected
ui-volume-unavailable = Its drive is locked or unreadable
ui-volume-unavailable-named = { "⁨" }{ $text }{ "⁩" } is locked or unreadable
# The status bar's word for the selected item's volume, among its marks.
ui-selection-offline = offline
ui-selection-unavailable = locked or unreadable
