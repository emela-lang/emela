" Vim/Neovim filetype plugin for Emela with markup (experimental).
" Language:  Emela
" Filenames: *.emelx

if exists("b:did_ftplugin")
  finish
endif

" The settings are those of `.emel`. The tree-sitter parser does not know markup, and is not
" started: it looks for a parser of the name of the filetype.
runtime! ftplugin/emela.vim
