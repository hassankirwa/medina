<#-- The sign-in form from "Centered Medina Remedies Sign-In". Field names and
     the form action are Keycloak's own, so brute-force protection and the
     password policy behave exactly as in the base theme. -->
<#import "template.ftl" as layout>
<#import "passkeys.ftl" as passkeys>
<@layout.registrationLayout displayMessage=!messagesPerField.existsError('username','password') displayInfo=true; section>
    <#if section = "header">
        ${msg("loginAccountTitle")}
        <span class="mr-subtitle">${msg("loginAccountSubtitle")}</span>
    <#elseif section = "form">
        <#if realm.password>
            <form id="kc-form-login" onsubmit="login.disabled = true; return true;" action="${url.loginAction}" method="post" novalidate>
                <#if !usernameHidden??>
                    <div class="mr-group">
                        <label for="username" class="mr-label"><#if !realm.loginWithEmailAllowed>${msg("username")}<#elseif !realm.registrationEmailAsUsername>${msg("usernameOrEmail")}<#else>${msg("email")}</#if></label>
                        <div class="mr-input-group mr-has-icon">
                            <span class="mr-icon mr-icon-user mr-input-icon" aria-hidden="true"></span>
                            <input id="username" class="mr-input" name="username" value="${(login.username!'')}" type="text"
                                   placeholder="${msg("usernamePlaceholder")}" autofocus
                                   autocomplete="${(enableWebAuthnConditionalUI?has_content)?then('username webauthn', 'username')}"
                                   aria-invalid="<#if messagesPerField.existsError('username','password')>true</#if>"
                                   <#if messagesPerField.existsError('username','password')>aria-describedby="input-error"</#if> dir="ltr"/>
                        </div>
                    </div>
                </#if>

                <div class="mr-group">
                    <label for="password" class="mr-label">${msg("password")}</label>
                    <div class="mr-input-group mr-has-icon" dir="ltr">
                        <span class="mr-icon mr-icon-lock mr-input-icon" aria-hidden="true"></span>
                        <input id="password" class="mr-input" name="password" type="password" autocomplete="current-password"
                               <#if usernameHidden??>autofocus</#if>
                               aria-invalid="<#if messagesPerField.existsError('username','password')>true</#if>"
                               <#if messagesPerField.existsError('username','password')>aria-describedby="input-error"</#if>/>
                        <button class="mr-eye" type="button" aria-label="${msg('showPassword')}" aria-controls="password" data-password-toggle
                                data-icon-show="mr-icon mr-icon-eye" data-icon-hide="mr-icon mr-icon-eye-off"
                                data-label-show="${msg('showPassword')}" data-label-hide="${msg('hidePassword')}">
                            <span class="mr-icon mr-icon-eye" aria-hidden="true"></span>
                        </button>
                    </div>
                    <#if messagesPerField.existsError('username','password')>
                        <p id="input-error" class="mr-field-error" aria-live="polite">${kcSanitize(messagesPerField.getFirstError('username','password'))?no_esc}</p>
                    </#if>
                </div>

                <div class="mr-settings">
                    <#if realm.rememberMe && !usernameHidden??>
                        <label class="mr-check-label"><input class="mr-check-input" id="rememberMe" name="rememberMe" type="checkbox" <#if login.rememberMe??>checked</#if>> ${msg("rememberMe")}</label>
                    <#else>
                        <span></span>
                    </#if>
                    <#if realm.resetPasswordAllowed>
                        <a class="mr-link" href="${url.loginResetCredentialsUrl}">${msg("doForgotPassword")}</a>
                    </#if>
                </div>

                <input type="hidden" id="id-hidden-input" name="credentialId" <#if auth.selectedCredential?has_content>value="${auth.selectedCredential}"</#if>/>
                <button class="mr-btn mr-btn-primary mr-btn-block" name="login" id="kc-login" type="submit">
                    ${msg("doLogIn")} <span class="mr-icon mr-icon-arrow" aria-hidden="true"></span>
                </button>
            </form>
        </#if>
        <@passkeys.conditionalUIData />
        <script type="module" src="${url.resourcesPath}/js/passwordVisibility.js"></script>
    <#elseif section = "info">
        <p class="mr-help-line">${msg("needHelp")} <strong>${msg("contactAdministrator")}</strong></p>
    </#if>
</@layout.registrationLayout>
