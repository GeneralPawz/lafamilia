# JNA finds the bindings' classes, fields and callbacks by name.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class io.generalpawz.lafamilia.core.** { *; }
-dontwarn java.awt.**
