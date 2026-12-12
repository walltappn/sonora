# Opens the simulator build and checks that it stays up.
phone=$(xcrun simctl list devices available | grep -m1 -oE 'iPhone 1[0-9][^(]*\([0-9A-F-]{36}' | grep -oE '[0-9A-F-]{36}')
xcrun simctl boot "$phone"
xcrun simctl bootstatus "$phone" -b > /dev/null
xcrun simctl install "$phone" build/Build/Products/Debug-iphonesimulator/Driftwave.app
xcrun simctl launch "$phone" org.sonorahq.ios
sleep 30
xcrun simctl io "$phone" screenshot launch.png
xcrun simctl spawn "$phone" launchctl list | grep org.sonorahq.ios
