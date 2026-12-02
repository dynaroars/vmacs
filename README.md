# vmacs

A minimalist, terminal-only Emacs variant written in Rust (no `ncurses` dependency—uses raw POSIX `termios` and ANSI escape sequences).

`vmacs` is derived from Hugh Barney's [Atto Emacs](https://github.com/hughbarney/atto) (originally derived from Anthony Howe's public domain *Anthony's Editor*).

## Building & Running

```sh
cargo build --release
./target/release/vmacs [filename]
```

## Features

* Minimalist, fast terminal-only Emacs keybindings (zero `ncurses` dependency, ~350 KB stripped binary)
* Multiple buffers and split windows (`C-x 1`, `C-x 2`, `C-x o`)
* Per-buffer undo (`C-_` / `Ctrl+Shift+-`) with coalescing and modified-flag tracking
* Incremental forward/reverse search (`C-s`, `C-r`) and query replace (`M-r`)
* Cut, copy, paste, kill-to-EOL, goto-line, native tab filename completion
* Basic syntax highlighting and native UTF-8 support

## vmacs Key Bindings

    C-A   beginning-of-line
    C-B   backward-character
    C-D   delete-char
    C-E   end-of-line
    C-F   forward-character
    C-G   Abort (at prompts)
    C-H   backspace
    C-I   handle-tab
    C-J   newline
    C-K   kill-to-eol
    C-L   refresh display
    C-M   Carriage Return
    C-N   next line
    C-P   previous line
    C-R   search-backwards
    C-S   search-forwards
    C-V   Page Down
    C-W   Kill Region (Cut)
    C-X   CTRL-X command prefix
    C-Y   Yank (Paste)
    C-_   Undo (Ctrl+Shift+-)

    M-<   Start of file
    M->   End of file
    M-v   Page Up
    M-f   Forward Word
    M-b   Backwards Word
    M-g   goto-line
    M-r   Search and Replace
    M-w   copy-region

    C-<spacebar> Set mark at current position.

    ^X^C  Exit. Any unsaved files will require confirmation.
    ^X^F  Find file; read into a new buffer created from filename.
    ^X^S  Save current buffer to disk, using the buffer's filename as the name of
    ^X^W  Write current buffer to disk. Type in a new filename at the prompt to
    ^Xi   Insert file at point
    ^X=   Show Character at position
    ^Xb   switch-to-buffer (Tab to complete, Enter for previous buffer)
    ^X^N  next-buffer
    ^Xn   next-buffer
    ^Xk   kill-buffer
    ^X0   delete-window
    ^X1   delete-other-windows
    ^X2   split-window-below
    ^X3   split-window-right
    ^Xo   other-window

    Home  Beginning-of-line
    End   End-of-line
    Del   Delete character under cursor
    Ins   Toggle Overwrite Mode
    Left  Move left
    Right Move point right
    Up    Move to the previous line
    Down  Move to the next line
    Backspace delete character on the left
    Ctrl+Up      beginning of file
    Ctrl+Down    end of file
    Ctrk+Left    Page Down
    Ctrl+Right   Page Up

### Copying and moving

    C-<spacebar> Set mark at current position
    ^W   Delete region
    ^Y   Yank back kill buffer at cursor
    M-w  Copy Region

A region is defined as the area between this mark and the current cursor position. The kill buffer is the text which has been most recently deleted or copied.

Generally, the procedure for copying or moving text is:
1. Mark out region using M-<spacebar> at the beginning and move the cursor to the end.
2. Delete it (with ^W) or copy it (with M-W) into the kill buffer.
3. Move the cursor to the desired location and yank it back (with ^Y).

### Searching

    C-S or C-R enters the search prompt, where you type the search string
    BACKSPACE - will reduce the search string, any other character will extend it
    C-S at the search prompt will search forward, will wrap at end of the buffer
    C-R at the search prompt will search backwards, will wrap at start of the buffer
    ESC will escape from the search prompt and return to the point of the match
    C-G abort the search and return to point before the search started

## Building on Ubuntu

When building on Ubuntu you will need to install the libcurses dev package.

    $ sudo apt-get install apt-file
    $ apt-file update

now search for which package would have curses.h and install it:

    $ apt-file search curses.h
    libncurses5-dev: /usr/include/curses.h
    $ sudo apt-get install libncurses5-dev

## Future Enhancements and Collaboration

The priority now is bug fixes and keeping the code count below 2000 lines. Bug fixes and optimisations are welcome especially if they deliver code reductions which make space for further fixes.

## Multiple Windows or Not?

Atto supports multiple windows !  This was the hardest part of the project to get working reliably.

The lack of multiple windows would have been quickly noticed as it is a very visible feature of the Emacs user interface.  It is very useful to be able to look at some code in one window whilst editing another section of the same file (or a different file) in another window.  As more than one window can access the same buffer the current point now has now to be associated with the window structure and updated back to the buffer structure whenever any gap or display code is called that accesses the point location. The strategy I used in the end was to treat the buffer as the master and update the window structure with copies of the critical values (point, page, epage, cursor row & col) after each display update of that window.  This is because the display code does the calculations necessary to reframe the screen when the point scrolls up off the screen or below the screen. Getting everything to work correctly when displaying the same buffer in more that one winow was a real challenge and took arpund 15-20 hours to get it working.

A multi-window display issue (specifically evident in a buffer-gap editor) was resolved in Atto 1.6.  This is where you are editing a file that is displayed in more than one window.  Say you are in window1 and delete 3 lines, the current point in the other windows (if the point is below the point in window1) have to be adjusted to take into account that their relative positions in the buffer have now shifted up. We do this by tracking the size of the text in the buffer before and after each command.  At the start of the display function we can work out the difference and adjust the other windows when they are updated. This mechanism works well even when inserting a text file that means that the gap has to be re-allocated.


## Known Issues

* Goto-line will fail to go to the very last line.  This is a special case that could easily be fixed.

## Copying

  Atto code is released to the public domain.
  hughbarney AT gmail.com 2017

## Acknowledgements
    Ed Davies for bringing Athony's Editor to my attention
    Anthony Howe for his original codebase
    Matt Fielding (Magnetic Realms) for providing fixes for multi-byte / wide characters, delete, backspace and cursor position
    The Infinnovation team for bug fixes to complete.c

## References

    [1] Perfect Emacs - https://github.com/hughbarney/pEmacs
    [2] Anthony's Editor - https://github.com/hughbarney/Anthony-s-Editor
    [3] MG - https://github.com/rzalamena/mg
    [4] Jonathan Payne, Buffer-Gap: http://ned.rubyforge.org/doc/buffer-gap.txt
    [5] Anthony Howe,  http://ned.rubyforge.org/doc/editor-101.txt
    [6] Anthony Howe, http://ned.rubyforge.org/doc/editor-102.txt

