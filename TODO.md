### New

- apk add xterm openbox --force (ship it inside)
- ~~add shop for apps~~ done: Kyanite Store (src/store). Pending: test on real KyaniteAndroid (agent EXEC), uninstall button, search box

- Make fullscreen trully full screen on kyaAndroid

- Add translation to 'applications, places, system... Based on selected language in Kaynkte Android. (Should not affect PC images), (Need to think about apps creating their own .desktop in english, like Internet by firefox

- Add more themes and allow to swap them

- Allow https://dl.google.com/linux/direct/google-chrome-stable_current_arm64.deb to install Chrome from the store (not available on debian repos)

- Add a default galery

- Set real wallpaper timming
- Integrate graphic server like termux:x11 on kyaniteAndroid (launch a separate window just for graphic frol withit the sh script)
- Xterm apparence + window title
- Country based wallpaper?

- add option to select the wallpaper from GUI

- Replace openbox for pure rust GUI or maybe kotlin (at minimum ship compressed openbox? to reduce install time)

- Test multiple GUI packages and icons / desktop like Firefox, Burp Suite, Chromium, etc
- Add classic folder stuff to KyaDesktop

- Add a 'shop/package manager' to install directly using the GUI without using terminal. (To help Microsoft Windows users)

- Remove debian bookmarks from Chromium

#### Termux scripts:

termux-x11 :1 -ac &
socat TCP-LISTEN:6001,bind=127.0.0.1,reuseaddr,fork UNIX-CONNECT:"$TMPDIR/.X11-unix/X1"


#### Visuals
- Swap default mouse. Allow transparency on xterm, set wallpaper, window name, background default color, etc

#### Performance
- Allow to download special tools like gcc/g++/rustc/llama.cpp/stablediffusion/etc outside of proot for extra performance.  
