" Vim/Neovim filetype plugin for Emela with markup (experimental).
" Language:  Emela
" Filenames: *.emelx

if exists("b:did_ftplugin")
  finish
endif

" The settings are those of `.emel`. The tree-sitter parser named `emela` reads markup too.
if has('nvim')
  lua vim.treesitter.language.register("emela", "emelx")
endif
runtime! ftplugin/emela.vim
