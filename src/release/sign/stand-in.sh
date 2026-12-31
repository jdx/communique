#!/bin/sh
# Stands in for one of Apple's tools in the tests. A test links to this file under
# the name of the tool, and writes what the tool does into a file next to the link.
#
# Linux refuses to start a file that any process has open for writing ("Text file
# busy"). A test that starts a script right after writing it can run into that: a
# process that another test starts at that moment has the open file too, for a short
# time. This file is never written, and reading the other one is always allowed.
# shellcheck source=/dev/null
. "$0.script"
