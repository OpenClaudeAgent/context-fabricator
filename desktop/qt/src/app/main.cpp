#include "Application.h"

#include <QGuiApplication>

int main(int argc, char *argv[]) {
    const QGuiApplication app(argc, argv);
    return ctxfab::runApplication(app);
}
