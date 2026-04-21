from __future__ import annotations

import logging

import boto3

from application.ports.sms_port import SmsPort
from config.settings import settings

logger = logging.getLogger(__name__)

_OTP_MESSAGES: dict[str, str] = {
    'en': 'Your LedgerMind OTP is: {otp}. Valid for 10 minutes.',
    'es': 'Tu OTP de LedgerMind es: {otp}. Válido por 10 minutos.',
    'de': 'Ihr LedgerMind OTP ist: {otp}. Gültig für 10 Minuten.',
    'fr': 'Votre OTP LedgerMind est: {otp}. Valide 10 minutes.',
    'hi': 'आपका LedgerMind OTP है: {otp}. 10 मिनट के लिए वैध।',
    'ar': 'رمز OTP الخاص بك في LedgerMind: {otp}. صالح لمدة 10 دقائق.',
}


class AwsSmsAdapter(SmsPort):
    """Send OTP messages via AWS End User Messaging (pinpoint-sms-voice-v2)."""

    def _client(self):
        kwargs: dict = {'region_name': settings.aws_region}
        if settings.aws_access_key_id:
            kwargs['aws_access_key_id'] = settings.aws_access_key_id
            kwargs['aws_secret_access_key'] = settings.aws_secret_access_key
        return boto3.client('pinpoint-sms-voice-v2', **kwargs)

    async def send_otp(self, phone: str, otp: str, locale: str = 'en') -> None:
        message = _OTP_MESSAGES.get(locale, _OTP_MESSAGES['en']).format(otp=otp)
        client = self._client()
        kwargs: dict = {
            'DestinationPhoneNumber': phone,
            'MessageBody': message,
            'MessageType': 'TRANSACTIONAL',
        }
        if settings.aws_sms_origination_number:
            kwargs['OriginationIdentity'] = settings.aws_sms_origination_number
        elif settings.aws_sms_sender_id:
            kwargs['OriginationIdentity'] = settings.aws_sms_sender_id
        client.send_text_message(**kwargs)
        logger.info('AWS SMS OTP sent to %s', phone)
