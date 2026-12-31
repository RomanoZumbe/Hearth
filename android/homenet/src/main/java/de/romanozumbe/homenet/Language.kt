package de.romanozumbe.homenet

/** The language of the texts in [HomeNetStatus.detail] and in error messages: German unless [english]. */
object HomeNetLanguage {
    @Volatile
    var english = false
}

internal fun tx(de: String, en: String) = if (HomeNetLanguage.english) en else de
