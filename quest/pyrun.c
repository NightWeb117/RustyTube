// The "python" program inside RustyTube for Meta Quest. Android apps can't ship a plain
// python program, so this tiny one starts Python (libpython3.x.so, from python.org's
// official Android build) with the same arguments. Built by build-apk.sh.
#include <Python.h>

int main(int argc, char **argv) {
    return Py_BytesMain(argc, argv);
}
