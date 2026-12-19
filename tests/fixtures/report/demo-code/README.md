# Demo code base

A small code base that the presence sketch's test fixtures cite. The tests copy it into a
fresh git repository, tagged `v1`, so that each citation is read at its revision. It is
written for those tests only: it is not a real service.

The hub calls each handler as a message arrives, without waiting for a call in progress
to end before the close handler of its connection: a heartbeat can be handled after the
close.
