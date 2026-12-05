"""A fixed GDS session, for recording its bytes. See research/bench/gds-session.

Not collected by `make test1`. Run it under strace to record the control port:

    strace -f -e trace=openat,read,write -x -s 100000 -o trace.txt \
        make test1 PYTEST_TESTS=test/one-board/session_measure.py PT_ARGS=-q
"""

import time

SESSION_NO_OPS = 5
SETTLE_S = 4


def test_session(fprime_test_api):
    for _ in range(SESSION_NO_OPS):
        fprime_test_api.send_and_assert_command("CdhCore.cmdDisp.CMD_NO_OP", timeout=5)
    fprime_test_api.send_and_assert_command(
        "CdhCore.cmdDisp.CMD_NO_OP_STRING", ["session"], timeout=5
    )
    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uhf.SET_FREQ", [437400000], timeout=5
    )
    # Telemetry and events keep arriving after the last command.
    time.sleep(SETTLE_S)
