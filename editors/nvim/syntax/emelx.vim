" Vim/Neovim syntax file for Emela with markup (experimental).
" Language:  Emela
" Filenames: *.emelx
"
" The code is that of syntax/emela.vim. The rules of markup are those of
" crates/emela-syntax/src/lexer/markup.rs.

if exists("b:current_syntax")
  finish
endif

runtime! syntax/emela.vim
unlet! b:current_syntax

let s:cpo_save = &cpo
set cpo&vim

" `<` opens markup where an operand starts and a name or `>` follows it. Elsewhere it compares: after
" a name, a number, a string, `)`, `]` or `}` on the same line. An element ends with `/>` or its closing tag.
" Those of the elements in it are theirs.
syntax region emelxElement matchgroup=emelxTag
      \ start="\%([0-9A-Za-z_)\]}"]\s*\)\@<!<\h\w*" end="/>" end="</\h\w*\s*>"
      \ contains=@emelxMarkup
syntax region emelxElement matchgroup=emelxTag
      \ start="\%([0-9A-Za-z_)\]}"]\s*\)\@<!<>" end="</>" contains=@emelxMarkup
" In the content of an element, any `<` before a name opens one.
syntax region emelxChild matchgroup=emelxTag start="<\h\w*" end="/>" end="</\h\w*\s*>" contained
      \ contains=@emelxMarkup
syntax region emelxChild matchgroup=emelxTag start="<>" end="</>" contained contains=@emelxMarkup

" The end of the opening tag.
syntax match emelxTag ">" contained
syntax match emelxAttribute "\<\h\w*\ze\s*=" contained nextgroup=emelxEquals skipwhite skipnl
" A `"` in the content is text: a string is only what is given to an attribute.
syntax match emelxEquals "=" contained nextgroup=emelxString,emelxHole skipwhite skipnl
syntax region emelxString start=+"+ skip=+\\\\\|\\"+ end=+"\|$+ contained
      \ contains=emelaEscape,emelaEscapeError,emelaInterp

" `{ ... }` holds ordinary code, with markup in it.
syntax region emelxHole matchgroup=emelaInterpDelim start="{" end="}" contained
      \ contains=@emelaCode,emelaInterpBrace

syntax cluster emelxMarkup contains=emelxChild,emelxTag,emelxAttribute,emelxHole,emelaInterp
syntax cluster emelaCode add=emelxElement

highlight default link emelxTag       Tag
highlight default link emelxAttribute Identifier
highlight default link emelxEquals    Operator
highlight default link emelxString    String

let b:current_syntax = "emelx"

let &cpo = s:cpo_save
unlet s:cpo_save
