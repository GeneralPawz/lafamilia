# Making a release

1. Raise `version` in `Cargo.toml`, and `versionName` and `versionCode` in
   `android/app/build.gradle.kts`, in one commit on `main`.
2. Tag it: `git tag v0.2.0 && git push origin v0.2.0`.
3. The workflow [`release.yml`](../.github/workflows/release.yml) runs all
   tests, pushes the server's image to `ghcr.io`, and makes a draft release
   with the signed app. Read it, try the app, publish it.

## The app's key

Android takes an update only if the same key has signed it. Make the key
once, and keep a copy where you keep your papers: without it nobody who has
the app can ever update it.

```sh
keytool -genkeypair -keystore release.jks -alias lafamilia -keyalg RSA -keysize 4096 -validity 10000
```

Give the repository two secrets (*Settings → Secrets and variables →
Actions*): `ANDROID_KEYSTORE`, which is `base64 -w0 release.jks`, and
`ANDROID_KEYSTORE_PASSWORD`. To sign on your own machine, set
`LAFAMILIA_KEYSTORE` to the file and `LAFAMILIA_KEYSTORE_PASSWORD`, and run
`make android` and `./gradlew :app:assembleRelease` in `android/`.
