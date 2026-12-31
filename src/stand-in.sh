#!/bin/sh
# Starts a script that a test wrote, in place of a real program. The test links to
# this file under the name of the program, and writes the script next to the link.
#
# Linux refuses to start a file that any process has open for writing ("Text file
# busy"). A test that starts a script right after writing it can run into that: a
# process that another test starts at that moment has the open file too, for a short
# time. This file is never written, and reading the other one is always allowed.
read -r interpreter <"$0.script"
# The first line can have an argument, as in `#!/usr/bin/env python3`.
# shellcheck disable=SC2086
exec ${interpreter#??} "$0.script" "$@"
