# The accounts program

A small C# program written for the known-answer test of the effects inventory
(`docs/effects-format.md`). It is read, never run. It uses the base library alone.

`AccountHandler.CreateAsync` follows the account sketch: find the account at a remote service, create
it if absent, read again after a timeout instead of creating again, save the identifier.

It holds effects the sketch does not have, and one no reading of the C# can show. They are listed in
`../expected.json`, which was frozen before the tool existed.
