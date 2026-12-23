# Blood friction: pkg/bcst

## A handle cannot carry its tree

rowan's `SyntaxNode` keeps its tree alive with a reference count, so `node.parent()` needs nothing
else. Blood has no hidden reference counts, so `bcst.Node` is a bare index and every query takes the
tree: `n.parent(t)`. (Holding a `view` of the tree in each handle was not tried: it would tie
every handle to a borrow of the tree.) Code ported
from rowan threads a `t: bcst.Tree` parameter through every function that touches the tree.
`Shared<Tree>` would avoid that at the price of atomic counts and `linear` handles.
