# The QML test host (main.cpp), built by tools/qmltest.py against the Qt kit (Quick and Qt Quick Test, the
# qmltestrunner's own libraries). Not part of the Cargo build.
cmake_minimum_required(VERSION 3.21)
project(qml_host LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)

find_package(Qt6 6.12 REQUIRED COMPONENTS Quick QuickTest Test)

add_executable(qml_host main.cpp)
target_link_libraries(qml_host PRIVATE Qt6::Quick Qt6::QuickTest)

# The Yandex picture jobs (crates/desktop-search/cpp/yandex_jobs.h): plain C++ on QtCore and QtGui, with no Rust and no Quick.
add_executable(yandex_jobs_test tst_yandex_jobs.cpp ../../../desktop-search/cpp/yandex_jobs.h)
target_include_directories(yandex_jobs_test PRIVATE ../../../desktop-search/cpp)
target_link_libraries(yandex_jobs_test PRIVATE Qt6::Core Qt6::Gui Qt6::Test)
