from __future__ import annotations

import logging

import boto3

from application.ports.email_port import EmailPort
from config.settings import settings

logger = logging.getLogger(__name__)

_OTP_MESSAGES: dict[str, tuple[str, str]] = {
    'en': ('Your LedgerMind OTP', 'Your LedgerMind one-time password is: {otp}. Valid for 10 minutes.'),
    'es': ('Tu OTP de LedgerMind', 'Tu código de un solo uso de LedgerMind es: {otp}. Válido por 10 minutos.'),
    'de': ('Ihr LedgerMind OTP', 'Ihr einmaliges LedgerMind-Passwort lautet: {otp}. Gültig für 10 Minuten.'),
    'fr': ('Votre OTP LedgerMind', 'Votre mot de passe à usage unique LedgerMind est : {otp}. Valide 10 minutes.'),
    'hi': ('आपका LedgerMind OTP', 'आपका LedgerMind एकबारगी पासवर्ड है: {otp}. 10 मिनट के लिए वैध।'),
    'ar': ('رمز OTP اللدجر مايند', 'رمز المرور الخاص بك في LedgerMind: {otp}. صالح لمدة 10 دقائق.'),
}


class AwsSesAdapter(EmailPort):
    """Send OTP emails via AWS Simple Email Service (SES)."""

    def _client(self):
        kwargs: dict = {'region_name': settings.aws_region}
        if settings.aws_access_key_id:
            kwargs['aws_access_key_id'] = settings.aws_access_key_id
            kwargs['aws_secret_access_key'] = settings.aws_secret_access_key
        return boto3.client('ses', **kwargs)

    async def send_otp(self, email: str, otp: str, locale: str = 'en') -> None:
        subject, body_template = _OTP_MESSAGES.get(locale, _OTP_MESSAGES['en'])
        body = body_template.format(otp=otp)
        client = self._client()
        client.send_email(
            Source=settings.aws_ses_from_email,
            Destination={'ToAddresses': [email]},
            Message={
                'Subject': {'Data': subject, 'Charset': 'UTF-8'},
                'Body': {'Text': {'Data': body, 'Charset': 'UTF-8'}},
            },
        )
        logger.info('SES OTP email sent to %s', email)
